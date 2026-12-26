use std::{
    panic::AssertUnwindSafe,
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use block2::RcBlock;
use objc2::{
    Message, exception,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus, AVFileType,
    AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaTypeVideo, AVVideoAllowFrameReorderingKey,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecType, AVVideoCodecTypeAppleProRes422HQ,
    AVVideoCodecTypeAppleProRes4444, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC, AVVideoCodecTypeHEVCWithAlpha,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey, AVVideoHeightKey,
    AVVideoProfileLevelH264HighAutoLevel, AVVideoProfileLevelKey, AVVideoQualityKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey, AVVideoWidthKey, AVVideoYCbCrMatrix_ITU_R_709_2,
    AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetIOSurface, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferPool, CVPixelBufferUnlockBaseAddress, kCVImageBufferAlphaChannelMode_PremultipliedAlpha,
    kCVImageBufferAlphaChannelMode_StraightAlpha, kCVImageBufferAlphaChannelModeKey,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunctionKey,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrixKey, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString, NSURL, ns_string};
use objc2_io_surface::IOSurfaceRef;

use crate::{Codec, Container, EncodeSummary, EncoderConfig, Fps, Frame, FrameSize, MediaError};

// why: these constants are weakly linked, so an older macOS can lack one.
macro_rules! constant {
    ($name:ident) => {{
        // SAFETY: reads a framework global that is never written after load; the Option is the weak-link check.
        let value = unsafe { $name };
        value.ok_or_else(|| $crate::MediaError::Native {
            message: format!("AVFoundation does not define {}", stringify!($name)),
        })?
    }};
}

mod audio;
pub(crate) mod pcm;
pub(crate) mod video;

const DEFAULT_BITRATE: i64 = 12_000_000;

const POLL: Duration = Duration::from_millis(1);

const FINISH_POLL: Duration = Duration::from_millis(10);

const STALL_LIMIT: Duration = Duration::from_secs(120);

const CANCEL_FINISH_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct AppleCancel(Arc<AtomicBool>);

impl AppleCancel {
    pub fn kill(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub struct AppleEncoder {
    config: EncoderConfig,
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    pool: ApplePixelPool,
    audio: Option<audio::AudioFeed>,
    alpha: Alpha,
    timescale: i32,
    cancel: AppleCancel,
    frames_written: u64,
    finished: bool,
    video_finished: bool,
}

// SAFETY: built on the engine thread, then moved once to the writer thread, which makes every later call.
// The creating thread keeps no Objective-C object, so none is used from two threads; the cancel flag is atomic.
unsafe impl Send for AppleEncoder {}

impl AppleEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, MediaError> {
        guarded("opening the encoder", || Self::open(config))
    }

    fn open(config: EncoderConfig) -> Result<Self, MediaError> {
        config.validate()?;
        check_support(&config)?;
        let timescale = media_timescale(config.fps)?;
        let file_type = match config.container()? {
            Container::Mp4 => constant!(AVFileTypeMPEG4),
            Container::Mov => constant!(AVFileTypeQuickTimeMovie),
            Container::WebM => return Err(MediaError::invalid_config("WebM is not supported by the native encoder")),
            Container::Gif => {
                return Err(MediaError::invalid_config(
                    "GIF is not supported by the native encoder; use --encoder ffmpeg",
                ));
            }
            Container::Matroska
            | Container::WebP
            | Container::APng
            | Container::Wav
            | Container::Mp3
            | Container::M4a => {
                return Err(MediaError::invalid_config(
                    "the native encoder writes .mp4 and .mov only; use --encoder ffmpeg",
                ));
            }
        };
        let file_type: &AVFileType = file_type;
        reserve_output(&config.output)?;
        let url = NSURL::from_file_path(&config.output).ok_or_else(|| {
            MediaError::invalid_config(format!("output path {} is not a file path", config.output.display()))
        })?;
        // SAFETY: the URL and the file type are live objects; the writer is owned by the returned encoder.
        let writer = unsafe { AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type) }
            .map_err(|error| native_error("creating the writer", &error))?;
        // SAFETY: setters, called before startWriting as AVAssetWriter requires.
        unsafe { writer.setShouldOptimizeForNetworkUse(config.faststart) };
        unsafe { writer.setMovieTimeScale(timescale) };

        let pool = ApplePixelPool::new(config.size)?;
        let (settings, alpha) = video_settings(&config)?;
        let video_type = constant!(AVMediaTypeVideo);
        // SAFETY: canApply is asked first, so a rejected setting is an error, not an exception.
        if !unsafe { writer.canApplyOutputSettings_forMediaType(Some(&settings), video_type) } {
            return Err(MediaError::Native {
                message: format!(
                    "AVAssetWriter refuses the {} video settings; if other videos are being encoded, wait for them, or use --encoder ffmpeg",
                    config.codec
                ),
            });
        }
        // SAFETY: the media type and settings were just checked.
        let video =
            unsafe { AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(video_type, Some(&settings)) };
        // SAFETY: a live input; media is written as fast as it is appended, not in real time.
        unsafe { video.setExpectsMediaDataInRealTime(false) };
        // SAFETY: a live input; the frames come from our own pool, so the adaptor needs no attributes to make one.
        let adaptor = unsafe {
            AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
                &video,
                None,
            )
        };
        // SAFETY: a setter, called before the input joins the writer.
        unsafe { video.setMediaTimeScale(timescale) };
        // SAFETY: a read of whether the writer accepts the input; the writer has not started.
        if !unsafe { writer.canAddInput(&video) } {
            return Err(MediaError::Native { message: "AVAssetWriter does not accept the video input".into() });
        }
        // SAFETY: canAddInput was checked above, and the writer has not started.
        unsafe { writer.addInput(&video) };

        let audio = audio::prepare(&writer, &config)?;

        // SAFETY: startWriting is called once, before any append or session.
        if !unsafe { writer.startWriting() } {
            return Err(writer_failure(&writer, "starting the writer"));
        }
        // SAFETY: called once, at zero, after startWriting.
        unsafe { writer.startSessionAtSourceTime(CMTime::new(0, timescale)) };

        Ok(Self {
            config,
            writer,
            video,
            adaptor,
            pool,
            audio,
            alpha,
            timescale,
            cancel: AppleCancel::default(),
            frames_written: 0,
            finished: false,
            video_finished: false,
        })
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.config
    }

    pub(crate) fn cancel_handle(&self) -> AppleCancel {
        self.cancel.clone()
    }

    pub fn zero_copy_pool(&self) -> Option<ApplePixelPool> {
        if self.alpha == Alpha::Straight {
            return None;
        }
        Some(self.pool.clone())
    }

    pub fn write_frame(&mut self, frame: &Frame) -> Result<(), MediaError> {
        if self.finished {
            return Err(MediaError::Writer("the encoder is already finishing".into()));
        }
        if self.frames_written >= self.config.frames {
            return Err(MediaError::Writer(format!(
                "frame {} exceeds the configured {} frames",
                self.frames_written, self.config.frames
            )));
        }
        if frame.size() != self.config.size {
            return Err(MediaError::invalid_frame(format!("frame is {}, expected {}", frame.size(), self.config.size)));
        }
        let time = self.frame_time(self.frames_written)?;
        guarded("writing a video frame", || self.write_frame_body(frame, time))?;
        self.frames_written += 1;
        Ok(())
    }

    fn write_frame_body(&mut self, frame: &Frame, time: CMTime) -> Result<(), MediaError> {
        let mut quiet_since = Instant::now();
        loop {
            self.check_running("waiting for the video input")?;
            let progressed = self.feed_audio()?;
            // SAFETY: a read of the video input's readiness.
            if unsafe { self.video.isReadyForMoreMediaData() } {
                return self.append(frame, time);
            }
            if progressed {
                quiet_since = Instant::now();
            } else {
                check_stall(quiet_since, "a video frame")?;
                thread::sleep(POLL);
            }
        }
    }

    fn feed_audio(&mut self) -> Result<bool, MediaError> {
        match self.audio.as_mut() {
            Some(feed) => feed.feed(&self.writer),
            None => Ok(false),
        }
    }

    pub fn finish(mut self) -> Result<EncodeSummary, MediaError> {
        guarded("finishing the video", || self.finish_body())?;
        let bytes = std::fs::metadata(&self.config.output)
            .map_err(|error| MediaError::io(format!("stat {}", self.config.output.display()), error))?
            .len();
        Ok(EncodeSummary {
            output: self.config.output.clone(),
            frames: self.frames_written,
            duration_s: self.config.duration_s(),
            bytes,
        })
    }

    fn finish_body(&mut self) -> Result<(), MediaError> {
        self.check_running("finishing the video")?;
        if self.frames_written != self.config.frames {
            self.abandon();
            return Err(MediaError::Writer(format!(
                "the encoder received {} of {} frames",
                self.frames_written, self.config.frames
            )));
        }
        self.mark_video_finished()?;
        self.drain_audio()?;
        self.finish_writing()
    }

    fn mark_video_finished(&mut self) -> Result<(), MediaError> {
        if self.video_finished {
            return Ok(());
        }
        self.check_running("finishing the video input")?;
        self.video_finished = true;
        // SAFETY: the writer is writing (checked just above), and the input is marked once.
        unsafe { self.video.markAsFinished() };
        Ok(())
    }

    fn drain_audio(&mut self) -> Result<(), MediaError> {
        let mut quiet_since = Instant::now();
        while !self.audio.as_ref().is_none_or(audio::AudioFeed::is_done) {
            self.check_running("writing the audio")?;
            let progressed = autoreleasepool(|_| self.feed_audio())?;
            if progressed {
                quiet_since = Instant::now();
            } else {
                check_stall(quiet_since, "the audio")?;
                thread::sleep(POLL);
            }
        }
        Ok(())
    }

    fn frame_time(&self, index: u64) -> Result<CMTime, MediaError> {
        let ticks_per_frame =
            i64::from(self.config.fps.den()) * (i64::from(self.timescale) / i64::from(self.config.fps.num()));
        let value = i64::try_from(index)
            .ok()
            .and_then(|index| index.checked_mul(ticks_per_frame))
            .ok_or_else(|| MediaError::invalid_config("frame time overflows the timescale"))?;
        // SAFETY: CMTimeMake only builds a value.
        Ok(unsafe { CMTime::new(value, self.timescale) })
    }

    fn check_running(&mut self, context: &str) -> Result<(), MediaError> {
        if self.cancel.is_cancelled() {
            self.abandon();
            return Err(MediaError::Writer("the encode was cancelled".into()));
        }
        // SAFETY: a read of the writer's state, on the thread that owns the writer.
        if unsafe { self.writer.status() } != AVAssetWriterStatus::Writing {
            let error = writer_failure(&self.writer, context);
            self.abandon();
            return Err(error);
        }
        Ok(())
    }

    fn abandon(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        // SAFETY: a read of the writer's state.
        if unsafe { self.writer.status() } == AVAssetWriterStatus::Writing {
            // SAFETY: the writer is writing, the state cancelWriting requires.
            unsafe { self.writer.cancelWriting() };
        }
    }

    fn finish_writing(&mut self) -> Result<(), MediaError> {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let abandoned = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&done);
        let gave_up = Arc::clone(&abandoned);
        let writer = self.writer.clone();
        let output = self.config.output.clone();
        let handler = RcBlock::new(move || {
            // why: AVAssetWriter must stay alive until it has called this handler.
            let _writer: &AVAssetWriter = &writer;
            if gave_up.load(Ordering::Acquire) {
                let _ = std::fs::remove_file(&output);
            }
            let (flag, changed) = &*signal;
            *lock(flag) = true;
            changed.notify_all();
        });
        self.finished = true;
        // SAFETY: the writer is writing (checked by finish_body); the handler lives until the wait ends.
        unsafe { self.writer.finishWritingWithCompletionHandler(&handler) };
        let (flag, changed) = &*done;
        let mut complete = lock(flag);
        let mut cancelled_at: Option<Instant> = None;
        while !*complete {
            if cancelled_at.is_none() && self.cancel.is_cancelled() {
                cancelled_at = Some(Instant::now());
                abandoned.store(true, Ordering::Release);
            }
            if cancelled_at.is_some_and(|at| at.elapsed() >= CANCEL_FINISH_WAIT) {
                return Err(MediaError::Writer("the encode was cancelled while the file was finishing".into()));
            }
            let (guard, _) = changed.wait_timeout(complete, FINISH_POLL).unwrap_or_else(PoisonError::into_inner);
            complete = guard;
        }
        drop(complete);
        if cancelled_at.is_some() {
            return Err(MediaError::Writer("the encode was cancelled while the file was finishing".into()));
        }
        // SAFETY: a read of the writer's final state, after its completion handler has run.
        if unsafe { self.writer.status() } == AVAssetWriterStatus::Completed {
            Ok(())
        } else {
            Err(writer_failure(&self.writer, "finishing the video"))
        }
    }

    fn append(&mut self, frame: &Frame, time: CMTime) -> Result<(), MediaError> {
        self.check_running("appending a video frame")?;
        let buffer = match frame.apple_pixel_buffer() {
            Some(painted) => painted.0.clone(),
            None => {
                let buffer = self.pool.checkout()?.0;
                {
                    let lock = PixelLock::new(&buffer, CVPixelBufferLockFlags(0))?;
                    fill(&lock, frame, self.alpha)?;
                }
                buffer
            }
        };
        attach_tags(&buffer, self.alpha);
        // SAFETY: the writer is writing and the input is ready; the adaptor retains the buffer.
        if unsafe { self.adaptor.appendPixelBuffer_withPresentationTime(&buffer, time) } {
            Ok(())
        } else {
            Err(writer_failure(&self.writer, "appending a video frame"))
        }
    }
}

impl Drop for AppleEncoder {
    fn drop(&mut self) {
        let _ = guarded("closing the encoder", || {
            self.abandon();
            Ok(())
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// why: AVFoundation's default scale of 600 rounds 1001/30000 s, so ours is a multiple of the numerator.
fn media_timescale(fps: Fps) -> Result<i32, MediaError> {
    let numerator = fps.num();
    let scale = if numerator < 600 { numerator.checked_mul(100) } else { Some(numerator) };
    scale
        .and_then(|scale| i32::try_from(scale).ok())
        .ok_or_else(|| MediaError::invalid_config(format!("fps {} has no usable media time scale", fps.as_arg())))
}

fn check_stall(quiet_since: Instant, waiting_for: &str) -> Result<(), MediaError> {
    if quiet_since.elapsed() < STALL_LIMIT {
        return Ok(());
    }
    Err(MediaError::Native {
        message: format!(
            "the encoder stalled: neither input accepted data for {} s while waiting for {waiting_for}",
            STALL_LIMIT.as_secs()
        ),
    })
}

fn check_support(config: &EncoderConfig) -> Result<(), MediaError> {
    if config.codec == Codec::HevcAlpha && config.container()? == Container::Mp4 {
        return Err(MediaError::invalid_config(
            "the native encoder writes HEVC with alpha to .mov only; use .mov or --encoder ffmpeg",
        ));
    }
    if config.codec == Codec::Vp9 {
        return Err(MediaError::invalid_config("VP9 is not supported by the native encoder; use --encoder ffmpeg"));
    }
    if config.pix_fmt.is_some_and(|format| format != config.codec.default_pix_fmt()) {
        return Err(MediaError::invalid_config(format!(
            "the native encoder chooses the pixel format for {}; leave pix_fmt unset",
            config.codec
        )));
    }
    Ok(())
}

// why: AVAssetWriter refuses a path that exists, even the empty file a render reserves.
fn reserve_output(output: &std::path::Path) -> Result<(), MediaError> {
    match std::fs::metadata(output) {
        Ok(metadata) if metadata.len() == 0 => std::fs::remove_file(output)
            .map_err(|error| MediaError::io(format!("removing the reserved file {}", output.display()), error)),
        Ok(_) => Err(MediaError::invalid_config(format!(
            "{} already has content; AVAssetWriter cannot overwrite it",
            output.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(MediaError::io(format!("checking {}", output.display()), error)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alpha {
    Opaque,
    Straight,
    Premultiplied,
}

fn video_settings(config: &EncoderConfig) -> Result<(Retained<NSDictionary<NSString, AnyObject>>, Alpha), MediaError> {
    let (codec_type, alpha): (&AVVideoCodecType, Alpha) = match config.codec {
        Codec::H264 => (constant!(AVVideoCodecTypeH264), Alpha::Opaque),
        Codec::Hevc => (constant!(AVVideoCodecTypeHEVC), Alpha::Opaque),
        Codec::HevcAlpha => (constant!(AVVideoCodecTypeHEVCWithAlpha), Alpha::Premultiplied),
        Codec::ProRes422 => (constant!(AVVideoCodecTypeAppleProRes422HQ), Alpha::Opaque),
        Codec::ProRes4444 => (constant!(AVVideoCodecTypeAppleProRes4444), Alpha::Straight),
        Codec::Vp9 => return Err(MediaError::invalid_config("VP9 is not supported by the native encoder")),
        Codec::Gif => {
            return Err(MediaError::invalid_config("GIF is not supported by the native encoder; use --encoder ffmpeg"));
        }
        Codec::ProResProxy
        | Codec::ProResLt
        | Codec::ProRes422Standard
        | Codec::Av1
        | Codec::WebpAnim
        | Codec::Apng => {
            return Err(MediaError::invalid_config(format!(
                "{} is not supported by the native encoder; use --encoder ffmpeg",
                config.codec
            )));
        }
    };
    let colour = dictionary(vec![
        (constant!(AVVideoColorPrimariesKey), object(constant!(AVVideoColorPrimaries_ITU_R_709_2))),
        (constant!(AVVideoTransferFunctionKey), object(constant!(AVVideoTransferFunction_ITU_R_709_2))),
        (constant!(AVVideoYCbCrMatrixKey), object(constant!(AVVideoYCbCrMatrix_ITU_R_709_2))),
    ]);
    let mut entries = vec![
        (constant!(AVVideoCodecKey), object(codec_type)),
        (constant!(AVVideoWidthKey), number(NSNumber::numberWithUnsignedInt(config.size.width))),
        (constant!(AVVideoHeightKey), number(NSNumber::numberWithUnsignedInt(config.size.height))),
        (constant!(AVVideoColorPropertiesKey), object(&*colour)),
    ];
    // why: ProRes is a fixed-quality codec, with no bit rate or CRF to set.
    if !matches!(config.codec, Codec::ProRes422 | Codec::ProRes4444) {
        let compression = compression_properties(config)?;
        entries.push((constant!(AVVideoCompressionPropertiesKey), object(&*compression)));
    }
    Ok((dictionary(entries), alpha))
}

fn compression_properties(config: &EncoderConfig) -> Result<Retained<NSDictionary<NSString, AnyObject>>, MediaError> {
    let mut entries = Vec::new();
    match (config.bitrate, config.crf) {
        (Some(bitrate), _) => {
            let bitrate = i64::try_from(bitrate)
                .map_err(|_| MediaError::invalid_config(format!("bit rate {bitrate} is too large")))?;
            entries.push((constant!(AVVideoAverageBitRateKey), number(NSNumber::numberWithLongLong(bitrate))));
        }
        (None, Some(crf)) => {
            // why: only a hardware encoder takes a quality for H.264, so AVFoundation refuses it when all are taken.
            entries.push((constant!(AVVideoQualityKey), number(NSNumber::numberWithFloat(quality_for_crf(crf)))));
        }
        (None, None) => {
            entries.push((constant!(AVVideoAverageBitRateKey), number(NSNumber::numberWithLongLong(DEFAULT_BITRATE))));
        }
    }
    entries.push((constant!(AVVideoAllowFrameReorderingKey), number(NSNumber::numberWithBool(true))));
    entries
        .push((constant!(AVVideoExpectedSourceFrameRateKey), number(NSNumber::numberWithDouble(config.fps.as_f64()))));
    if config.codec == Codec::H264 {
        entries.push((constant!(AVVideoProfileLevelKey), object(constant!(AVVideoProfileLevelH264HighAutoLevel))));
    }
    if config.codec == Codec::Hevc {
        // why: the software encoder that takes over when the hardware is busy writes 10-bit video unless told Main.
        entries.push((constant!(AVVideoProfileLevelKey), object(ns_string!("HEVC_Main_AutoLevel"))));
    }
    Ok(dictionary(entries))
}

fn quality_for_crf(crf: u8) -> f32 {
    (1.0 - f32::from(crf) / 51.0).clamp(0.0, 1.0)
}

fn pixel_attributes(width: u32, height: u32) -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: reads CoreVideo's key constants, which are initialised when the framework loads.
    let (format_key, width_key, height_key, surfaces_key, metal_key) = unsafe {
        (
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferWidthKey,
            kCVPixelBufferHeightKey,
            kCVPixelBufferIOSurfacePropertiesKey,
            kCVPixelBufferMetalCompatibilityKey,
        )
    };
    let key = |name: &'static CFString| -> &'static NSString {
        // SAFETY: CFString and NSString are toll-free bridged, so the pointer is a valid NSString.
        unsafe { &*core::ptr::from_ref(name).cast::<NSString>() }
    };
    // why: an empty dictionary is how CoreVideo is asked for IOSurface-backed buffers.
    let surfaces = NSDictionary::<NSString, AnyObject>::from_retained_objects::<NSString>(&[], &[]);
    dictionary(vec![
        (key(format_key), number(NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA))),
        (key(width_key), number(NSNumber::numberWithUnsignedInt(width))),
        (key(height_key), number(NSNumber::numberWithUnsignedInt(height))),
        (key(surfaces_key), object(&*surfaces)),
        (key(metal_key), number(NSNumber::numberWithBool(true))),
    ])
}

pub(super) fn dictionary(
    entries: Vec<(&NSString, Retained<AnyObject>)>,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, values): (Vec<&NSString>, Vec<Retained<AnyObject>>) = entries.into_iter().unzip();
    NSDictionary::from_retained_objects::<NSString>(&keys, &values)
}

pub(super) fn number(value: Retained<NSNumber>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an NSObject, and so an AnyObject: the cast only widens the static type.
    unsafe { Retained::cast_unchecked(value) }
}

pub(super) fn object<T: Message>(value: &T) -> Retained<AnyObject> {
    // SAFETY: `value` is a live Objective-C object, so retaining it gives a valid +1 reference.
    let retained =
        unsafe { Retained::retain((value as *const T).cast_mut()) }.expect("a live Objective-C object is never null");
    // SAFETY: as above, the cast only widens the static type to AnyObject.
    unsafe { Retained::cast_unchecked(retained) }
}

// why: AVFoundation throws when hardware runs out, and its temporary objects hold one of the Mac's few encoder sessions.
pub(crate) fn guarded<T>(context: &str, body: impl FnOnce() -> Result<T, MediaError>) -> Result<T, MediaError> {
    autoreleasepool(|_| {
        exception::catch(AssertUnwindSafe(body)).unwrap_or_else(|thrown| {
            let reason = thrown.map_or_else(|| "an unnamed exception".to_owned(), |thrown| thrown.to_string());
            Err(MediaError::Native { message: format!("{context}: {reason}") })
        })
    })
}

pub(super) fn native_error(context: &str, error: &NSError) -> MediaError {
    let (description, domain, code) = (error.localizedDescription(), error.domain(), error.code());
    MediaError::Native { message: format!("{context}: {description} ({domain} error {code})") }
}

pub(super) fn writer_failure(writer: &AVAssetWriter, context: &str) -> MediaError {
    // SAFETY: reads of the writer's state.
    let (error, status) = unsafe { (writer.error(), writer.status()) };
    match error {
        Some(error) => native_error(context, &error),
        None => MediaError::Native { message: format!("{context}: AVAssetWriter status is {}", status_name(status)) },
    }
}

fn status_name(status: AVAssetWriterStatus) -> &'static str {
    if status == AVAssetWriterStatus::Unknown {
        "unknown"
    } else if status == AVAssetWriterStatus::Writing {
        "writing"
    } else if status == AVAssetWriterStatus::Completed {
        "completed"
    } else if status == AVAssetWriterStatus::Failed {
        "failed"
    } else if status == AVAssetWriterStatus::Cancelled {
        "cancelled"
    } else {
        "not a known status"
    }
}

fn new_pixel_buffer(pool: &CVPixelBufferPool) -> Result<CFRetained<CVPixelBuffer>, MediaError> {
    let mut created: *mut CVPixelBuffer = std::ptr::null_mut();
    // SAFETY: the pool is live and the out pointer is valid for one write.
    let status = unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut created)) };
    let Some(buffer) = NonNull::new(created).filter(|_| status == 0) else {
        return Err(MediaError::Native { message: format!("CVPixelBufferPoolCreatePixelBuffer returned {status}") });
    };
    // SAFETY: the pool returns a +1 reference (the create rule), which CFRetained releases on drop.
    Ok(unsafe { CFRetained::from_raw(buffer) })
}

struct PixelLock<'a> {
    buffer: &'a CVPixelBuffer,
    flags: CVPixelBufferLockFlags,
}

impl<'a> PixelLock<'a> {
    fn new(buffer: &'a CVPixelBuffer, flags: CVPixelBufferLockFlags) -> Result<Self, MediaError> {
        // SAFETY: the buffer is live; the matching unlock is in Drop, which runs only after a successful lock.
        let status = unsafe { CVPixelBufferLockBaseAddress(buffer, flags) };
        if status != 0 {
            return Err(MediaError::Native { message: format!("CVPixelBufferLockBaseAddress returned {status}") });
        }
        Ok(Self { buffer, flags })
    }
}

impl Drop for PixelLock<'_> {
    fn drop(&mut self) {
        // SAFETY: balances the successful lock in PixelLock::new, with its flags.
        let _ = unsafe { CVPixelBufferUnlockBaseAddress(self.buffer, self.flags) };
    }
}

#[derive(Clone)]
pub struct ApplePixelPool(CFRetained<CVPixelBufferPool>);

// SAFETY: CoreVideo pools are thread-safe CF objects; any thread may create buffers from one.
unsafe impl Send for ApplePixelPool {}
// SAFETY: as above; the pool is only read through CoreVideo calls.
unsafe impl Sync for ApplePixelPool {}

impl ApplePixelPool {
    // why: AVFoundation can free the pool its adaptor offers on another thread while that pool is being read.
    fn new(size: FrameSize) -> Result<Self, MediaError> {
        let attributes = pixel_attributes(size.width, size.height);
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged, and the dictionary outlives the call.
        let attributes = unsafe { &*core::ptr::from_ref(&*attributes).cast::<CFDictionary>() };
        let mut created: *mut CVPixelBufferPool = std::ptr::null_mut();
        // SAFETY: the attributes hold CoreVideo's keys and values, and the out pointer is valid for one write.
        let status = unsafe { CVPixelBufferPool::create(None, None, Some(attributes), NonNull::from(&mut created)) };
        let Some(pool) = NonNull::new(created).filter(|_| status == 0) else {
            return Err(MediaError::Native { message: format!("CVPixelBufferPoolCreate returned {status}") });
        };
        // SAFETY: a pool created above with a +1 retain count, which CFRetained takes over.
        Ok(Self(unsafe { CFRetained::from_raw(pool) }))
    }

    pub fn checkout(&self) -> Result<ApplePixelBuffer, MediaError> {
        new_pixel_buffer(&self.0).map(ApplePixelBuffer)
    }
}

pub struct ApplePixelBuffer(CFRetained<CVPixelBuffer>);

// SAFETY: a CVPixelBuffer is a refcounted CF object; its pixels are only touched under its lock or by the GPU before
// the frame is handed over.
unsafe impl Send for ApplePixelBuffer {}
// SAFETY: as above; shared access only reads under a read-only lock.
unsafe impl Sync for ApplePixelBuffer {}

impl ApplePixelBuffer {
    pub fn io_surface(&self) -> Option<CFRetained<IOSurfaceRef>> {
        CVPixelBufferGetIOSurface(Some(&self.0))
    }

    pub fn size(&self) -> FrameSize {
        FrameSize::new(CVPixelBufferGetWidth(&self.0) as u32, CVPixelBufferGetHeight(&self.0) as u32)
    }

    pub(crate) fn straight_rgba(&self) -> Result<Vec<u8>, MediaError> {
        let lock = PixelLock::new(&self.0, CVPixelBufferLockFlags::ReadOnly)?;
        let (width, height) = (CVPixelBufferGetWidth(lock.buffer), CVPixelBufferGetHeight(lock.buffer));
        let stride = CVPixelBufferGetBytesPerRow(lock.buffer);
        let base = CVPixelBufferGetBaseAddress(lock.buffer);
        if base.is_null() || stride < width * 4 {
            return Err(MediaError::Native { message: "the pixel buffer has no readable pixels".into() });
        }
        let mut rgba = vec![0u8; width * height * 4];
        for (y, target) in rgba.chunks_exact_mut(width * 4).enumerate() {
            // SAFETY: the buffer is locked, so `base` is valid for `height` rows of `stride` bytes, `stride >= width * 4`.
            let source = unsafe { std::slice::from_raw_parts(base.cast::<u8>().add(y * stride), width * 4) };
            straight_from_premultiplied_bgra(source, target);
        }
        Ok(rgba)
    }
}

fn straight_from_premultiplied_bgra(source: &[u8], target: &mut [u8]) {
    for (bgra, rgba) in source.as_chunks::<4>().0.iter().zip(target.as_chunks_mut::<4>().0) {
        let alpha = u32::from(bgra[3]);
        if alpha == 0 {
            *rgba = [0, 0, 0, 0];
            continue;
        }
        let straight = |channel: u8| ((u32::from(channel) * 255 + alpha / 2) / alpha).min(255) as u8;
        *rgba = [straight(bgra[2]), straight(bgra[1]), straight(bgra[0]), bgra[3]];
    }
}

fn fill(lock: &PixelLock<'_>, frame: &Frame, alpha: Alpha) -> Result<(), MediaError> {
    let buffer = lock.buffer;
    let size = frame.size();
    let width = CVPixelBufferGetWidth(buffer);
    let height = CVPixelBufferGetHeight(buffer);
    let stride = CVPixelBufferGetBytesPerRow(buffer);
    let base = CVPixelBufferGetBaseAddress(buffer);
    let row = size.width as usize * 4;
    if width != size.width as usize
        || height != size.height as usize
        || base.is_null()
        || stride < row
        || frame.data().len() != row * height
    {
        return Err(MediaError::Native {
            message: format!("the pixel buffer ({width}x{height}, stride {stride}) does not match the frame {size}"),
        });
    }
    if row == 0 || height == 0 {
        return Ok(());
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON; the size/stride/length checks above ensure
        // `base` is valid for `height` rows of `stride` bytes (`stride >= row`) and disjoint from `frame.data()`.
        unsafe { simd_neon::fill(frame.data(), base.cast::<u8>(), row, height, stride, alpha) };
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    for (y, source) in frame.data().chunks_exact(row).enumerate() {
        // SAFETY: the buffer is locked, so `base` is valid for `height` rows of `stride` bytes. This row lies
        // inside those rows, and nothing else references the buffer while the loop runs.
        let target = unsafe { std::slice::from_raw_parts_mut(base.cast::<u8>().add(y * stride), row) };
        convert_row(source, target, alpha);
    }
    Ok(())
}

#[cfg(any(test, not(all(target_arch = "aarch64", target_feature = "neon"))))]
fn convert_row(source: &[u8], target: &mut [u8], alpha: Alpha) {
    let source = source.as_chunks::<4>().0;
    let target = target.as_chunks_mut::<4>().0;
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: `cfg(target_feature = "neon")` guarantees NEON support on this target.
        unsafe { simd_neon::convert_row(source, target, alpha) };
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    convert_row_scalar(source, target, alpha);
}

fn convert_row_scalar(source: &[[u8; 4]], target: &mut [[u8; 4]], alpha: Alpha) {
    match alpha {
        Alpha::Opaque if source.iter().all(|pixel| pixel[3] == 255) => {
            swizzle(source, target, |channel, _| channel, |_| 255);
        }
        Alpha::Opaque => swizzle(source, target, premultiply, |_| 255),
        Alpha::Straight => swizzle(source, target, |channel, _| channel, |alpha| alpha),
        Alpha::Premultiplied => swizzle(source, target, premultiply, |alpha| alpha),
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd_neon {
    use std::arch::aarch64::*;

    use super::{Alpha, convert_row_scalar};

    const BGRA_SHUFFLE: [u8; 16] = [2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15];

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn fill(rgba: &[u8], base: *mut u8, row: usize, height: usize, stride: usize, alpha: Alpha) {
        for (y, source) in rgba.chunks_exact(row).take(height).enumerate() {
            // SAFETY: caller guarantees `base` is valid for `height` rows of `stride` bytes (`stride >= row`)
            // and disjoint from `rgba`.
            let target = unsafe { std::slice::from_raw_parts_mut(base.add(y * stride), row) };
            let source = source.as_chunks::<4>().0;
            let target = target.as_chunks_mut::<4>().0;
            // SAFETY: `source` and `target` are valid pixel slices of length `row / 4`.
            unsafe { convert_row(source, target, alpha) };
        }
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn convert_row(source: &[[u8; 4]], target: &mut [[u8; 4]], alpha: Alpha) {
        let len = source.len().min(target.len());
        let source = &source[..len];
        let target = &mut target[..len];
        let mut x = 0usize;
        match alpha {
            Alpha::Straight => {
                // SAFETY: `BGRA_SHUFFLE` is 16 bytes.
                let mask = unsafe { vld1q_u8(BGRA_SHUFFLE.as_ptr()) };
                while x + 16 <= len {
                    // SAFETY: `x + 16 <= len` keeps all 64 bytes within `source` and `target`.
                    unsafe {
                        let p0 = vld1q_u8(source.as_ptr().add(x).cast());
                        let p1 = vld1q_u8(source.as_ptr().add(x + 4).cast());
                        let p2 = vld1q_u8(source.as_ptr().add(x + 8).cast());
                        let p3 = vld1q_u8(source.as_ptr().add(x + 12).cast());
                        vst1q_u8(target.as_mut_ptr().add(x).cast(), vqtbl1q_u8(p0, mask));
                        vst1q_u8(target.as_mut_ptr().add(x + 4).cast(), vqtbl1q_u8(p1, mask));
                        vst1q_u8(target.as_mut_ptr().add(x + 8).cast(), vqtbl1q_u8(p2, mask));
                        vst1q_u8(target.as_mut_ptr().add(x + 12).cast(), vqtbl1q_u8(p3, mask));
                    }
                    x += 16;
                }
                while x + 4 <= len {
                    // SAFETY: `x + 4 <= len` keeps all 16 bytes within `source` and `target`.
                    unsafe {
                        let p = vld1q_u8(source.as_ptr().add(x).cast());
                        vst1q_u8(target.as_mut_ptr().add(x).cast(), vqtbl1q_u8(p, mask));
                    }
                    x += 4;
                }
            }
            Alpha::Opaque | Alpha::Premultiplied => {
                let opaque = matches!(alpha, Alpha::Opaque);
                let all_255_16 = vdupq_n_u8(255);
                while x + 16 <= len {
                    // SAFETY: `x + 16 <= len` keeps all 64 bytes within `source`.
                    let px = unsafe { vld4q_u8(source.as_ptr().add(x).cast()) };
                    let out = if vminvq_u8(px.3) == 255 {
                        uint8x16x4_t(px.2, px.1, px.0, px.3)
                    } else {
                        let a_lo = vget_low_u8(px.3);
                        let a_hi = vget_high_u8(px.3);
                        let out_b = premul_16(px.2, a_lo, a_hi);
                        let out_g = premul_16(px.1, a_lo, a_hi);
                        let out_r = premul_16(px.0, a_lo, a_hi);
                        let out_a = if opaque { all_255_16 } else { px.3 };
                        uint8x16x4_t(out_b, out_g, out_r, out_a)
                    };
                    // SAFETY: `x + 16 <= len` keeps all 64 bytes within `target`.
                    unsafe { vst4q_u8(target.as_mut_ptr().add(x).cast(), out) };
                    x += 16;
                }
                if x + 8 <= len {
                    // SAFETY: `x + 8 <= len` keeps all 32 bytes within `source`.
                    let px = unsafe { vld4_u8(source.as_ptr().add(x).cast()) };
                    let out = if vminv_u8(px.3) == 255 {
                        uint8x8x4_t(px.2, px.1, px.0, px.3)
                    } else {
                        let out_b = premul_8(px.2, px.3);
                        let out_g = premul_8(px.1, px.3);
                        let out_r = premul_8(px.0, px.3);
                        let out_a = if opaque { vdup_n_u8(255) } else { px.3 };
                        uint8x8x4_t(out_b, out_g, out_r, out_a)
                    };
                    // SAFETY: `x + 8 <= len` keeps all 32 bytes within `target`.
                    unsafe { vst4_u8(target.as_mut_ptr().add(x).cast(), out) };
                    x += 8;
                }
            }
        }
        if x < len {
            convert_row_scalar(&source[x..], &mut target[x..], alpha);
        }
    }

    #[target_feature(enable = "neon")]
    #[inline]
    fn premul_8(c: uint8x8_t, a: uint8x8_t) -> uint8x8_t {
        // why: `(c * a + 128 + ((c * a + 128) >> 8)) >> 8` equals `(c * a + 127) / 255` for all u8 pairs.
        let t = vmlal_u8(vdupq_n_u16(128), c, a);
        vshrn_n_u16::<8>(vsraq_n_u16::<8>(t, t))
    }

    #[target_feature(enable = "neon")]
    #[inline]
    fn premul_16(c: uint8x16_t, a_lo: uint8x8_t, a_hi: uint8x8_t) -> uint8x16_t {
        vcombine_u8(premul_8(vget_low_u8(c), a_lo), premul_8(vget_high_u8(c), a_hi))
    }
}

fn swizzle(source: &[[u8; 4]], target: &mut [[u8; 4]], colour: impl Fn(u8, u8) -> u8, out_alpha: impl Fn(u8) -> u8) {
    for (pixel, out) in source.iter().zip(target.iter_mut()) {
        let [red, green, blue, alpha] = *pixel;
        *out = [colour(blue, alpha), colour(green, alpha), colour(red, alpha), out_alpha(alpha)];
    }
}

fn premultiply(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

fn attach_tags(buffer: &CVPixelBuffer, alpha: Alpha) {
    // SAFETY: the keys and values are CoreVideo's constant strings; ShouldPropagate keeps the tags with the buffer.
    unsafe {
        let primaries: &CFType = kCVImageBufferColorPrimaries_ITU_R_709_2.as_ref();
        buffer.set_attachment(kCVImageBufferColorPrimariesKey, primaries, CVAttachmentMode::ShouldPropagate);
        let transfer: &CFType = kCVImageBufferTransferFunction_ITU_R_709_2.as_ref();
        buffer.set_attachment(kCVImageBufferTransferFunctionKey, transfer, CVAttachmentMode::ShouldPropagate);
        let matrix: &CFType = kCVImageBufferYCbCrMatrix_ITU_R_709_2.as_ref();
        buffer.set_attachment(kCVImageBufferYCbCrMatrixKey, matrix, CVAttachmentMode::ShouldPropagate);
        let mode = match alpha {
            Alpha::Opaque => None,
            Alpha::Straight => Some(kCVImageBufferAlphaChannelMode_StraightAlpha),
            Alpha::Premultiplied => Some(kCVImageBufferAlphaChannelMode_PremultipliedAlpha),
        };
        if let Some(mode) = mode {
            let mode: &CFType = mode.as_ref();
            buffer.set_attachment(kCVImageBufferAlphaChannelModeKey, mode, CVAttachmentMode::ShouldPropagate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_pixels_are_copied_as_bgra_with_alpha_255() {
        let mut target = [0u8; 8];
        convert_row(&[1, 2, 3, 255, 4, 5, 6, 255], &mut target, Alpha::Opaque);
        assert_eq!(target, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn transparent_pixels_composite_to_black() {
        let mut target = [9u8; 4];
        convert_row(&[200, 100, 50, 0], &mut target, Alpha::Opaque);
        assert_eq!(target, [0, 0, 0, 255]);
    }

    #[test]
    fn half_alpha_is_composited_for_opaque_codecs() {
        let mut target = [0u8; 4];
        convert_row(&[255, 0, 128, 128], &mut target, Alpha::Opaque);
        assert_eq!(target, [64, 0, 128, 255]);
    }

    #[test]
    fn prores_4444_keeps_straight_colour_and_alpha() {
        let mut target = [0u8; 4];
        convert_row(&[255, 0, 128, 128], &mut target, Alpha::Straight);
        assert_eq!(target, [128, 0, 255, 128]);
    }

    #[test]
    fn opaque_row_mixing_alpha_255_and_128_is_composited_per_pixel() {
        let mut target = [0u8; 8];
        convert_row(&[1, 2, 3, 255, 255, 0, 128, 128], &mut target, Alpha::Opaque);
        assert_eq!(target, [3, 2, 1, 255, 64, 0, 128, 255]);
    }

    #[test]
    fn hevc_alpha_premultiplies_colour_and_keeps_alpha() {
        let mut target = [0u8; 4];
        convert_row(&[255, 0, 0, 128], &mut target, Alpha::Premultiplied);
        assert_eq!(target, [0, 0, 128, 128]);
    }

    #[test]
    fn premultiply_rounds_to_nearest_and_never_overflows() {
        assert_eq!(premultiply(255, 255), 255);
        assert_eq!(premultiply(255, 254), 254);
        assert_eq!(premultiply(0, 200), 0);
        assert_eq!(premultiply(100, 1), 0);
        assert_eq!(premultiply(200, 128), 100);
    }

    #[test]
    fn crf_maps_linearly_to_quality() {
        assert_eq!(quality_for_crf(0), 1.0);
        assert_eq!(quality_for_crf(51), 0.0);
        assert!((quality_for_crf(18) - 0.647).abs() < 0.001);
    }

    #[test]
    fn media_time_scale_is_a_multiple_of_the_numerator() {
        assert_eq!(media_timescale(Fps::new(30_000, 1001)).unwrap(), 30_000);
        assert_eq!(media_timescale(Fps::new(30, 1)).unwrap(), 3_000);
        assert_eq!(media_timescale(Fps::new(24, 1)).unwrap(), 2_400);
        assert_eq!(media_timescale(Fps::new(600, 1)).unwrap(), 600);
    }

    #[test]
    fn neon_matches_scalar_across_widths_and_alphas() {
        let widths = [0usize, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 19, 31, 32, 33, 63, 64, 65];
        let alphas = [0u8, 1, 127, 128, 254, 255];
        for width in widths {
            let mut patterns: Vec<Vec<u8>> = alphas
                .iter()
                .map(|&fixed_alpha| {
                    (0..width)
                        .flat_map(|x| {
                            let base = (x * 37) as u8;
                            [base, base.wrapping_add(71), base.wrapping_add(149), fixed_alpha]
                        })
                        .collect()
                })
                .collect();
            let mixed: Vec<u8> = (0..width)
                .flat_map(|x| {
                    let a = alphas[x % alphas.len()];
                    [(x * 53) as u8, (x * 97 + 13) as u8, (x * 193 + 41) as u8, a]
                })
                .collect();
            patterns.push(mixed);
            if width > 0 {
                for dip_pos in [0usize, width / 2, width - 1] {
                    let mut mostly_opaque: Vec<u8> =
                        (0..width).flat_map(|x| [(x * 29) as u8, (x * 61) as u8, (x * 113) as u8, 255]).collect();
                    mostly_opaque[dip_pos * 4 + 3] = 128;
                    patterns.push(mostly_opaque);
                }
            }
            for src in &patterns {
                for mode in [Alpha::Opaque, Alpha::Premultiplied, Alpha::Straight] {
                    let mut actual = vec![0xA5u8; width * 4];
                    let mut scalar = vec![0xA5u8; width * 4];
                    convert_row(src, &mut actual, mode);
                    convert_row_scalar(src.as_chunks::<4>().0, scalar.as_chunks_mut::<4>().0, mode);
                    assert_eq!(actual, scalar, "width={width} mode={mode:?}");
                    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
                    {
                        let mut neon = vec![0xA5u8; width * 4];
                        // SAFETY: guarded by `cfg(all(target_arch = "aarch64", target_feature = "neon"))`.
                        unsafe {
                            simd_neon::convert_row(src.as_chunks::<4>().0, neon.as_chunks_mut::<4>().0, mode);
                        }
                        assert_eq!(neon, scalar, "neon width={width} mode={mode:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn strided_fill_matches_scalar_for_all_65536_channel_alpha_pairs() {
        let width = 256usize;
        let height = 256usize;
        let row = width * 4;
        let stride = row + 28;
        let mut src = Vec::with_capacity(row * height);
        for alpha in 0..=255u8 {
            for c in 0..=255u8 {
                src.extend_from_slice(&[c, c.wrapping_add(1), 255u8.wrapping_sub(c), alpha]);
            }
        }
        for mode in [Alpha::Opaque, Alpha::Premultiplied, Alpha::Straight] {
            let mut scalar_buf = vec![0xCCu8; stride * height];
            for (y, row_src) in src.chunks_exact(row).enumerate() {
                let dst = &mut scalar_buf[y * stride..y * stride + row];
                convert_row_scalar(row_src.as_chunks::<4>().0, dst.as_chunks_mut::<4>().0, mode);
            }

            #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
            {
                let mut neon_buf = vec![0xCCu8; stride * height];
                // SAFETY: `neon_buf` holds `height * stride` writable bytes (`stride >= row`) disjoint from `src`.
                unsafe { simd_neon::fill(&src, neon_buf.as_mut_ptr(), row, height, stride, mode) };
                assert_eq!(neon_buf, scalar_buf, "strided fill mismatch for {mode:?}");
                for y in 0..height {
                    assert!(neon_buf[y * stride + row..(y + 1) * stride].iter().all(|&b| b == 0xCC));
                }
            }

            #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
            {
                let mut row_buf = vec![0xCCu8; stride * height];
                for (y, row_src) in src.chunks_exact(row).enumerate() {
                    convert_row(row_src, &mut row_buf[y * stride..y * stride + row], mode);
                }
                assert_eq!(row_buf, scalar_buf);
            }
        }
    }

    #[test]
    fn premultiplied_bgra_reads_back_as_straight_rgba() {
        let mut rgba = [0u8; 12];
        straight_from_premultiplied_bgra(&[30, 20, 10, 255, 0, 64, 128, 128, 9, 9, 9, 0], &mut rgba);
        assert_eq!(rgba, [10, 20, 30, 255, 255, 128, 0, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn a_pixel_buffer_frame_from_the_pool_is_appended_as_it_is() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("zero-copy.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 12, Codec::H264);
        let mut encoder = AppleEncoder::new(config).unwrap();
        let pool = encoder.zero_copy_pool().expect("an opaque codec lends its pool");
        for index in 0..6u8 {
            let rgba = Frame::filled(size, [index * 40, 200, 30, 255]);
            let buffer = pool.checkout().unwrap();
            {
                let lock = PixelLock::new(&buffer.0, CVPixelBufferLockFlags(0)).unwrap();
                fill(&lock, &rgba, Alpha::Opaque).unwrap();
            }
            assert!(buffer.io_surface().is_some(), "the pool's buffers are IOSurface-backed");
            let frame = Frame::from_apple_pixel_buffer(buffer);
            assert_eq!(frame.data(), rgba.data());
            encoder.write_frame(&frame).unwrap();
            encoder.write_frame(&frame).unwrap();
        }
        encoder.finish().unwrap();
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 12);
        assert_eq!(info.color_primaries.as_deref(), Some("bt709"));
        assert_eq!(info.color_transfer.as_deref(), Some("bt709"));
        assert_eq!(info.color_space.as_deref(), Some("bt709"));
    }

    #[test]
    fn an_exception_from_apple_is_a_typed_error() {
        let past_the_end = || {
            let empty = NSDictionary::<NSString, AnyObject>::from_retained_objects::<NSString>(&[], &[]).allKeys();
            // SAFETY: an index past the end throws NSRangeException, which is what this test wants.
            Ok(unsafe { objc2::msg_send![&*empty, objectAtIndex: 5usize] })
        };
        let error = guarded::<Option<Retained<AnyObject>>>("reading a list", past_the_end).unwrap_err();
        assert_eq!(error.code(), crate::code::NATIVE);
        assert!(error.to_string().contains("reading a list: ***"), "{error}");
    }

    #[test]
    fn prores_4444_lends_no_pool_because_it_takes_straight_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let config = EncoderConfig::new(
            dir.path().join("straight.mov"),
            FrameSize::new(64, 48),
            Fps::new(30, 1),
            1,
            Codec::ProRes4444,
        );
        let encoder = AppleEncoder::new(config).unwrap();
        assert!(encoder.zero_copy_pool().is_none());
    }
}
