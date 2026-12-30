use std::{
    collections::VecDeque,
    ffi::c_void,
    panic::AssertUnwindSafe,
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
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
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, CMTimeFlags, CMVideoCodecType,
    CMVideoFormatDescription, CMVideoFormatDescriptionCreate, CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    kCMBlockBufferAssureMemoryNowFlag, kCMBlockBufferNoErr, kCMSampleAttachmentKey_DependsOnOthers,
    kCMSampleAttachmentKey_NotSync, kCMTimeInvalid, kCMVideoCodecType_H264, kCMVideoCodecType_HEVC,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
    kCVImageBufferAlphaChannelMode_PremultipliedAlpha, kCVImageBufferAlphaChannelMode_StraightAlpha,
    kCVImageBufferAlphaChannelModeKey, kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferColorPrimariesKey,
    kCVImageBufferTransferFunction_ITU_R_709_2, kCVImageBufferTransferFunctionKey,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrixKey, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString, NSURL, ns_string};
use objc2_io_surface::IOSurfaceRef;
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty, kVTCompressionPropertyKey_AllowFrameReordering,
    kVTCompressionPropertyKey_AverageBitRate, kVTCompressionPropertyKey_ColorPrimaries,
    kVTCompressionPropertyKey_DataRateLimits, kVTCompressionPropertyKey_ExpectedFrameRate,
    kVTCompressionPropertyKey_MaxKeyFrameInterval, kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality,
    kVTCompressionPropertyKey_ProfileLevel, kVTCompressionPropertyKey_Quality, kVTCompressionPropertyKey_RealTime,
    kVTCompressionPropertyKey_TransferFunction, kVTCompressionPropertyKey_YCbCrMatrix,
    kVTEncodeFrameOptionKey_ForceKeyFrame, kVTProfileLevel_H264_High_AutoLevel, kVTProfileLevel_HEVC_Main_AutoLevel,
    kVTPropertyNotSupportedErr,
};

use crate::{Codec, Container, EncodeSummary, EncoderConfig, Fps, Frame, FrameLayout, FrameSize, MediaError};

// why: these constants are weakly linked, so an older macOS can lack one.
macro_rules! constant {
    ($name:ident) => {{
        // SAFETY: reads a framework global that is never written after load; the Option is the weak-link check.
        let value = unsafe { $name };
        value
            .ok_or_else(|| $crate::MediaError::native(format!("AVFoundation does not define {}", stringify!($name))))?
    }};
}

mod audio;
pub(crate) mod pcm;
pub(crate) mod video;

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
    pool_420v: OnceLock<Option<ApplePixelPool>>,
    audio: Option<audio::AudioFeed>,
    alpha: Alpha,
    timescale: i32,
    cancel: AppleCancel,
    frames_written: u64,
    finished: bool,
    video_finished: bool,
}

// SAFETY: built on the engine thread, then moved once to the writer thread with an atomic cancel flag.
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
            return Err(MediaError::native(format!(
                "AVAssetWriter refuses the {} video settings; if other videos are being encoded, wait for them, or use --encoder ffmpeg",
                config.codec
            )));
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
            return Err(MediaError::native("AVAssetWriter does not accept the video input"));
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
            pool_420v: OnceLock::new(),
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

    pub fn zero_copy_420v_pool(&self) -> Option<ApplePixelPool> {
        if self.alpha == Alpha::Straight
            || !(self.config.size.width.is_multiple_of(2) && self.config.size.height.is_multiple_of(2))
        {
            return None;
        }
        self.pool_420v.get_or_init(|| ApplePixelPool::new_420v(self.config.size).ok()).clone()
    }

    pub fn write_frame(&mut self, frame: &Frame) -> Result<(), MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        if self.frames_written >= self.config.frames {
            return Err(MediaError::writer(format!(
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
        if let Some(projection) = self.config.spherical {
            crate::mp4::inject_spherical_metadata(&self.config.output, projection)?;
        }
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
            return Err(MediaError::writer(format!(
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
        frame_time(self.config.fps, self.timescale, index)
    }

    fn check_running(&mut self, context: &str) -> Result<(), MediaError> {
        if self.cancel.is_cancelled() {
            self.abandon();
            return Err(MediaError::writer("the encode was cancelled"));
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
        self.finished = true;
        finish_writer(&self.writer, &self.config.output, &self.cancel)
    }

    fn append(&mut self, frame: &Frame, time: CMTime) -> Result<(), MediaError> {
        self.check_running("appending a video frame")?;
        let buffer = match frame.apple_pixel_buffer() {
            Some(painted) => {
                if self.alpha == Alpha::Straight && painted.is_420v() {
                    return Err(MediaError::invalid_frame(
                        "cannot append a 420v pixel buffer to a straight-alpha codec",
                    ));
                }
                painted.wait_gpu().map_err(MediaError::native)?;
                painted.buffer.clone()
            }
            None => {
                let buffer = self.pool.checkout()?.buffer;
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

fn frame_ticks(fps: Fps, timescale: i32) -> i64 {
    i64::from(fps.den()) * (i64::from(timescale) / i64::from(fps.num()))
}

fn frame_time(fps: Fps, timescale: i32, index: u64) -> Result<CMTime, MediaError> {
    let ticks = frame_ticks(fps, timescale);
    let value = i64::try_from(index)
        .ok()
        .and_then(|index| index.checked_mul(ticks))
        .ok_or_else(|| MediaError::invalid_config("frame time overflows the timescale"))?;
    // SAFETY: CMTime::new only builds a value.
    Ok(unsafe { CMTime::new(value, timescale) })
}

fn frame_duration(fps: Fps, timescale: i32) -> CMTime {
    // SAFETY: CMTime::new only builds a value.
    unsafe { CMTime::new(frame_ticks(fps, timescale), timescale) }
}

fn cmtime_is_numeric(time: CMTime) -> bool {
    time.flags.contains(CMTimeFlags::Valid) && !time.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
}

fn finish_writer(
    writer: &Retained<AVAssetWriter>,
    output: &std::path::Path,
    cancel: &AppleCancel,
) -> Result<(), MediaError> {
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let abandoned = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&done);
    let gave_up = Arc::clone(&abandoned);
    let writer_ref = writer.clone();
    let output = output.to_owned();
    let handler = RcBlock::new(move || {
        // why: AVAssetWriter must stay alive until it has called this handler.
        let _writer: &AVAssetWriter = &writer_ref;
        if gave_up.load(Ordering::Acquire) {
            let _ = std::fs::remove_file(&output);
        }
        let (flag, changed) = &*signal;
        *lock(flag) = true;
        changed.notify_all();
    });
    // SAFETY: the writer is writing (checked by caller); the handler lives until the wait ends.
    unsafe { writer.finishWritingWithCompletionHandler(&handler) };
    let (flag, changed) = &*done;
    let mut complete = lock(flag);
    let mut cancelled_at: Option<Instant> = None;
    while !*complete {
        if cancelled_at.is_none() && cancel.is_cancelled() {
            cancelled_at = Some(Instant::now());
            abandoned.store(true, Ordering::Release);
        }
        if cancelled_at.is_some_and(|at| at.elapsed() >= CANCEL_FINISH_WAIT) {
            return Err(MediaError::writer("the encode was cancelled while the file was finishing"));
        }
        let (guard, _) = changed.wait_timeout(complete, FINISH_POLL).unwrap_or_else(PoisonError::into_inner);
        complete = guard;
    }
    drop(complete);
    if cancelled_at.is_some() {
        return Err(MediaError::writer("the encode was cancelled while the file was finishing"));
    }
    // SAFETY: a read of the writer's final state, after its completion handler has run.
    if unsafe { writer.status() } == AVAssetWriterStatus::Completed {
        Ok(())
    } else {
        Err(writer_failure(writer, "finishing the video"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct H264SliceParams {
    pub sps_id: u32,
    pub pps_id: u32,
    pub log2_max_frame_num: u32,
    pub pic_order_cnt_type: u32,
    pub log2_max_pic_order_cnt_lsb: u32,
    pub total_mbs: u32,
    pub deblocking_filter_control_present: bool,
    pub nal_unit_header_length: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct H264PskipState {
    next_frame_num: u32,
    next_poc_lsb: u32,
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, byte_pos: 0, bit_pos: 0 }
    }

    fn read_bit(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.byte_pos)?;
        let bit = (byte >> (7 - self.bit_pos)) & 1;
        self.bit_pos += 1;
        if self.bit_pos == 8 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
        Some(bit)
    }

    fn read_bits(&mut self, count: u32) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | u32::from(self.read_bit()?);
        }
        Some(value)
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while self.read_bit()? == 0 {
            zeros += 1;
            if zeros >= 32 {
                return None;
            }
        }
        let suffix = if zeros == 0 { 0 } else { self.read_bits(zeros)? };
        ((1u32 << zeros) - 1).checked_add(suffix)
    }

    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let magnitude = (code + 1) >> 1;
        if code & 1 == 1 { i32::try_from(magnitude).ok() } else { i32::try_from(magnitude).ok().map(|v| -v) }
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    bits_in_current: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self { bytes: Vec::with_capacity(16), current: 0, bits_in_current: 0 }
    }

    fn write_bit(&mut self, bit: u8) {
        self.current = (self.current << 1) | (bit & 1);
        self.bits_in_current += 1;
        if self.bits_in_current == 8 {
            self.bytes.push(self.current);
            self.current = 0;
            self.bits_in_current = 0;
        }
    }

    fn write_bits(&mut self, value: u32, count: u32) {
        for shift in (0..count).rev() {
            self.write_bit(((value >> shift) & 1) as u8);
        }
    }

    fn write_ue(&mut self, value: u32) {
        let code_num = u64::from(value) + 1;
        let bits = 64 - code_num.leading_zeros();
        self.write_bits(0, bits - 1);
        self.write_bits(code_num as u32, bits);
    }

    fn write_se(&mut self, value: i32) {
        let code_num = if value > 0 {
            (value as u32).saturating_mul(2).saturating_sub(1)
        } else {
            value.unsigned_abs().saturating_mul(2)
        };
        self.write_ue(code_num);
    }

    fn into_rbsp(mut self) -> Vec<u8> {
        self.write_bit(1);
        while self.bits_in_current != 0 {
            self.write_bit(0);
        }
        self.bytes
    }
}

fn strip_emulation_prevention(nal_payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal_payload.len());
    let mut zeros = 0usize;
    for &byte in nal_payload {
        if zeros >= 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

fn insert_emulation_prevention(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + 4);
    let mut zeros = 0usize;
    for &byte in rbsp {
        if zeros >= 2 && byte <= 0x03 {
            out.push(0x03);
            zeros = 0;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

fn skip_scaling_list(reader: &mut BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = reader.read_se()?;
            next_scale = (last_scale + delta + 256) % 256;
        }
        last_scale = if next_scale == 0 { last_scale } else { next_scale };
    }
    Some(())
}

fn parse_h264_sps_pps(sps_nalu: &[u8], pps_nalu: &[u8], nal_unit_header_length: i32) -> Option<H264SliceParams> {
    if nal_unit_header_length != 4 {
        return None;
    }
    let (&sps_hdr, sps_body) = sps_nalu.split_first()?;
    let (&pps_hdr, pps_body) = pps_nalu.split_first()?;
    if (sps_hdr & 0x1F) != 7 || (pps_hdr & 0x1F) != 8 {
        return None;
    }

    let sps_rbsp = strip_emulation_prevention(sps_body);
    let mut sps = BitReader::new(&sps_rbsp);
    let profile_idc = sps.read_bits(8)?;
    let _constraint_flags = sps.read_bits(8)?;
    let _level_idc = sps.read_bits(8)?;
    let sps_id = sps.read_ue()?;
    if matches!(profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma_format_idc = sps.read_ue()?;
        if chroma_format_idc == 3 && sps.read_bit()? == 1 {
            return None;
        }
        let _bit_depth_luma_minus8 = sps.read_ue()?;
        let _bit_depth_chroma_minus8 = sps.read_ue()?;
        let _qpprime_y_zero_transform_bypass = sps.read_bit()?;
        if sps.read_bit()? == 1 {
            let list_count = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..list_count {
                if sps.read_bit()? == 1 {
                    skip_scaling_list(&mut sps, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    let log2_max_frame_num_minus4 = sps.read_ue()?;
    if log2_max_frame_num_minus4 > 12 {
        return None;
    }
    let pic_order_cnt_type = sps.read_ue()?;
    let log2_max_pic_order_cnt_lsb = match pic_order_cnt_type {
        0 => {
            let minus4 = sps.read_ue()?;
            if minus4 > 12 {
                return None;
            }
            minus4 + 4
        }
        2 => 0,
        _ => return None,
    };
    let _max_num_ref_frames = sps.read_ue()?;
    let _gaps_in_frame_num = sps.read_bit()?;
    let pic_width_in_mbs = sps.read_ue()?.checked_add(1)?;
    let pic_height_in_map_units = sps.read_ue()?.checked_add(1)?;
    if sps.read_bit()? != 1 {
        return None;
    }
    let total_mbs = pic_width_in_mbs.checked_mul(pic_height_in_map_units)?;

    let pps_rbsp = strip_emulation_prevention(pps_body);
    let mut pps = BitReader::new(&pps_rbsp);
    let pps_id = pps.read_ue()?;
    let pps_sps_id = pps.read_ue()?;
    if pps_sps_id != sps_id {
        return None;
    }
    // why: CABAC P_SKIP uses context-adaptive bin coding; fall back to normal encode rather than emitting CAVLC.
    if pps.read_bit()? != 0 {
        return None;
    }
    if pps.read_bit()? != 0 {
        return None;
    }
    if pps.read_ue()? != 0 {
        return None;
    }
    let _num_ref_idx_l0_default_active_minus1 = pps.read_ue()?;
    let _num_ref_idx_l1_default_active_minus1 = pps.read_ue()?;
    if pps.read_bit()? != 0 {
        return None;
    }
    let _weighted_bipred_idc = pps.read_bits(2)?;
    let _pic_init_qp_minus26 = pps.read_se()?;
    let _pic_init_qs_minus26 = pps.read_se()?;
    let _chroma_qp_index_offset = pps.read_se()?;
    let deblocking_filter_control_present = pps.read_bit()? != 0;
    let _constrained_intra_pred_flag = pps.read_bit()?;
    if pps.read_bit()? != 0 {
        return None;
    }

    Some(H264SliceParams {
        sps_id,
        pps_id,
        log2_max_frame_num: log2_max_frame_num_minus4 + 4,
        pic_order_cnt_type,
        log2_max_pic_order_cnt_lsb,
        total_mbs,
        deblocking_filter_control_present,
        nal_unit_header_length,
    })
}

fn extract_h264_slice_params(desc: &CMFormatDescription) -> Option<H264SliceParams> {
    let mut sps_ptr: *const u8 = std::ptr::null();
    let mut sps_len = 0usize;
    let mut count = 0usize;
    let mut nal_header_len = 0i32;
    // SAFETY: reads parameter set 0 (SPS) from a live H.264 CMFormatDescription.
    let sps_status = unsafe {
        CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            desc,
            0,
            &mut sps_ptr,
            &mut sps_len,
            &mut count,
            &mut nal_header_len,
        )
    };
    if sps_status != 0 || count < 2 || sps_ptr.is_null() || sps_len == 0 {
        return None;
    }
    let mut pps_ptr: *const u8 = std::ptr::null();
    let mut pps_len = 0usize;
    // SAFETY: count >= 2 was checked above, so parameter set 1 (PPS) exists in `desc`.
    let pps_status = unsafe {
        CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            desc,
            1,
            &mut pps_ptr,
            &mut pps_len,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if pps_status != 0 || pps_ptr.is_null() || pps_len == 0 {
        return None;
    }
    // SAFETY: pointers stay valid for the lifetime of `desc` and match the returned lengths.
    let sps = unsafe { std::slice::from_raw_parts(sps_ptr, sps_len) };
    let pps = unsafe { std::slice::from_raw_parts(pps_ptr, pps_len) };
    parse_h264_sps_pps(sps, pps, nal_header_len)
}

fn parse_avcc_slice_header(avcc_bytes: &[u8], params: &H264SliceParams) -> Option<H264PskipState> {
    let mut offset = 0usize;
    let max_frame_num = 1u32 << params.log2_max_frame_num;
    while offset + 4 <= avcc_bytes.len() {
        let nalu_len = u32::from_be_bytes([
            avcc_bytes[offset],
            avcc_bytes[offset + 1],
            avcc_bytes[offset + 2],
            avcc_bytes[offset + 3],
        ]) as usize;
        offset += 4;
        if offset + nalu_len > avcc_bytes.len() || nalu_len == 0 {
            return None;
        }
        let nalu = &avcc_bytes[offset..offset + nalu_len];
        offset += nalu_len;
        let nal_ref_idc = (nalu[0] >> 5) & 0x03;
        let nal_unit_type = nalu[0] & 0x1F;
        if nal_unit_type != 1 && nal_unit_type != 5 {
            continue;
        }
        let rbsp = strip_emulation_prevention(&nalu[1..]);
        let mut reader = BitReader::new(&rbsp);
        let _first_mb_in_slice = reader.read_ue()?;
        let _slice_type = reader.read_ue()?;
        let _pps_id = reader.read_ue()?;
        let frame_num = reader.read_bits(params.log2_max_frame_num)?;
        if nal_unit_type == 5 {
            let _idr_pic_id = reader.read_ue()?;
        }
        let next_poc_lsb = if params.pic_order_cnt_type == 0 {
            let max_poc_lsb = 1u32 << params.log2_max_pic_order_cnt_lsb;
            let poc_lsb = reader.read_bits(params.log2_max_pic_order_cnt_lsb)?;
            (poc_lsb + 2) % max_poc_lsb
        } else {
            0
        };
        let next_frame_num = if nal_ref_idc != 0 { (frame_num + 1) % max_frame_num } else { frame_num };
        return Some(H264PskipState { next_frame_num, next_poc_lsb });
    }
    None
}

fn parse_sample_buffer_slice_header(sample: &CMSampleBuffer, params: &H264SliceParams) -> Option<H264PskipState> {
    // SAFETY: reads block buffer metadata from a live CMSampleBuffer.
    let block = unsafe { sample.data_buffer()? };
    let len = unsafe { block.data_length() };
    let mut offset = 0usize;
    let mut len_buf = [0u8; 4];
    let mut header_buf = [0u8; 68];
    while offset + 4 <= len {
        // SAFETY: `offset + 4 <= len` and `len_buf` has 4 writable bytes.
        let status =
            unsafe { block.copy_data_bytes(offset, 4, NonNull::new_unchecked(len_buf.as_mut_ptr().cast::<c_void>())) };
        if status != kCMBlockBufferNoErr {
            return None;
        }
        let nalu_len = u32::from_be_bytes(len_buf) as usize;
        offset += 4;
        if offset + nalu_len > len || nalu_len == 0 {
            return None;
        }
        let take = nalu_len.min(64);
        header_buf[..4].copy_from_slice(&(take as u32).to_be_bytes());
        // SAFETY: `offset + take <= len` and `header_buf[4..4 + take]` is writable.
        let status = unsafe {
            block.copy_data_bytes(
                offset,
                take,
                NonNull::new_unchecked(header_buf[4..].as_mut_ptr().cast::<c_void>()),
            )
        };
        if status != kCMBlockBufferNoErr {
            return None;
        }
        let nal_unit_type = header_buf[4] & 0x1F;
        if nal_unit_type == 1 || nal_unit_type == 5 {
            return parse_avcc_slice_header(&header_buf[..4 + take], params);
        }
        offset += nalu_len;
    }
    None
}

pub fn synthesize_avc_pskip_nalu(params: &H264SliceParams, frame_num: u32, pic_order_cnt_lsb: u32) -> Vec<u8> {
    let mut writer = BitWriter::new();
    writer.write_ue(0);
    writer.write_ue(0);
    writer.write_ue(params.pps_id);
    writer.write_bits(frame_num, params.log2_max_frame_num);
    if params.pic_order_cnt_type == 0 {
        writer.write_bits(pic_order_cnt_lsb, params.log2_max_pic_order_cnt_lsb);
    }
    writer.write_bit(0);
    writer.write_bit(0);
    writer.write_se(0);
    if params.deblocking_filter_control_present {
        writer.write_ue(0);
        writer.write_se(0);
        writer.write_se(0);
    }
    writer.write_ue(params.total_mbs);
    let rbsp = writer.into_rbsp();
    let ebsp = insert_emulation_prevention(&rbsp);
    let mut nalu = Vec::with_capacity(1 + ebsp.len());
    // why: nal_ref_idc = 0 marks the P_SKIP slice non-reference so it never alters DPB or frame_num.
    nalu.push(0x01);
    nalu.extend_from_slice(&ebsp);
    nalu
}

fn build_avcc_sample_buffer(
    nalu: &[u8],
    format_description: &CMFormatDescription,
    pts: CMTime,
    duration: CMTime,
) -> Result<CFRetained<CMSampleBuffer>, MediaError> {
    let nalu_len =
        u32::try_from(nalu.len()).map_err(|_| MediaError::native("synthesized P_SKIP NALU exceeds u32 length"))?;
    let mut avcc = Vec::with_capacity(4 + nalu.len());
    avcc.extend_from_slice(&nalu_len.to_be_bytes());
    avcc.extend_from_slice(nalu);
    let total_len = avcc.len();

    let mut raw_block: *mut CMBlockBuffer = std::ptr::null_mut();
    // SAFETY: CoreMedia allocates and owns the backing memory under kCMBlockBufferAssureMemoryNowFlag.
    let block_status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            std::ptr::null_mut(),
            total_len,
            None,
            std::ptr::null(),
            0,
            total_len,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut raw_block),
        )
    };
    let Some(block_ptr) = NonNull::new(raw_block).filter(|_| block_status == kCMBlockBufferNoErr) else {
        return Err(MediaError::native(format!("CMBlockBufferCreateWithMemoryBlock returned OSStatus {block_status}")));
    };
    // SAFETY: create_with_memory_block returned a +1 reference.
    let block = unsafe { CFRetained::from_raw(block_ptr) };
    // SAFETY: `avcc` holds `total_len` readable bytes and `block` was allocated with length `total_len`.
    let copy_status = unsafe {
        CMBlockBuffer::replace_data_bytes(
            NonNull::new_unchecked(avcc.as_ptr().cast_mut().cast::<c_void>()),
            &block,
            0,
            total_len,
        )
    };
    if copy_status != kCMBlockBufferNoErr {
        return Err(MediaError::native(format!("CMBlockBufferReplaceDataBytes returned OSStatus {copy_status}")));
    }

    let timing = CMSampleTimingInfo { duration, presentationTimeStamp: pts, decodeTimeStamp: pts };
    let sample_size = total_len;
    let mut raw_sample: *mut CMSampleBuffer = std::ptr::null_mut();
    // SAFETY: block, format_description, timing, and sample_size stay live for CMSampleBufferCreateReady.
    let sample_status = unsafe {
        CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(format_description),
            1,
            1,
            &timing,
            1,
            &sample_size,
            NonNull::from(&mut raw_sample),
        )
    };
    let Some(sample_ptr) = NonNull::new(raw_sample).filter(|_| sample_status == 0) else {
        return Err(MediaError::native(format!("CMSampleBufferCreateReady returned OSStatus {sample_status}")));
    };
    // SAFETY: create_ready returned a +1 reference.
    let sample = unsafe { CFRetained::from_raw(sample_ptr) };

    // SAFETY: creates and writes the per-sample attachment dictionary marking this frame as a non-IDR P-frame.
    if let Some(attachments) = unsafe { sample.sample_attachments_array(true) }
        && attachments.count() > 0
    {
        let dict_ptr = unsafe { attachments.value_at_index(0) };
        if !dict_ptr.is_null() {
            let dict = unsafe { &*dict_ptr.cast::<CFMutableDictionary>() };
            let true_val: *const c_void = core::ptr::from_ref(CFBoolean::new(true)).cast();
            unsafe {
                CFMutableDictionary::set_value(
                    Some(dict),
                    core::ptr::from_ref(kCMSampleAttachmentKey_NotSync).cast(),
                    true_val,
                );
                CFMutableDictionary::set_value(
                    Some(dict),
                    core::ptr::from_ref(kCMSampleAttachmentKey_DependsOnOthers).cast(),
                    true_val,
                );
            }
        }
    }
    Ok(sample)
}

pub struct VtEncodedParams {
    pub codec_type: CMVideoCodecType,
    pub format_description: CFRetained<CMFormatDescription>,
    pub last_pts: Option<CMTime>,
    pub last_dts: Option<CMTime>,
}

// SAFETY: CMFormatDescription is immutable after creation and CMTime is plain value data.
unsafe impl Send for VtEncodedParams {}

struct VtSample(CFRetained<CMSampleBuffer>);

// SAFETY: CMSampleBuffer from VTCompressionSession is immutable once delivered to the callback.
unsafe impl Send for VtSample {}

struct VtSinkState {
    samples: VecDeque<VtSample>,
    error: Option<MediaError>,
    dropped: u64,
}

struct VtSink {
    queue: Mutex<VtSinkState>,
    changed: Condvar,
}

impl VtSink {
    fn new() -> Self {
        Self {
            queue: Mutex::new(VtSinkState { samples: VecDeque::new(), error: None, dropped: 0 }),
            changed: Condvar::new(),
        }
    }
}

unsafe extern "C-unwind" fn vt_output_callback(
    output_callback_ref_con: *mut c_void,
    _source_frame_ref_con: *mut c_void,
    status: i32,
    info_flags: VTEncodeInfoFlags,
    sample_buffer: *mut CMSampleBuffer,
) {
    if output_callback_ref_con.is_null() {
        return;
    }
    // SAFETY: VtSession keeps the boxed VtSink alive until after VTCompressionSessionInvalidate returns.
    let sink = unsafe { &*output_callback_ref_con.cast::<VtSink>() };
    let mut state = lock(&sink.queue);
    if status != 0 {
        if state.error.is_none() {
            state.error =
                Some(MediaError::native(format!("VTCompressionSession encode failed with OSStatus {status}")));
        }
    } else if info_flags.contains(VTEncodeInfoFlags::FrameDropped) || sample_buffer.is_null() {
        state.dropped += 1;
    } else {
        // SAFETY: status is 0 and sample_buffer is non-null, so retaining gives a valid +1 reference.
        let sample = unsafe { CFRetained::retain(NonNull::new_unchecked(sample_buffer)) };
        state.samples.push_back(VtSample(sample));
    }
    sink.changed.notify_all();
}

struct VtSession {
    session: CFRetained<VTCompressionSession>,
    sink: Box<VtSink>,
    invalidated: bool,
}

// SAFETY: VTCompressionSession is thread-safe after creation; VtSink synchronizes callback output with a Mutex.
unsafe impl Send for VtSession {}

impl VtSession {
    fn with_profile(
        config: &EncoderConfig,
        pixel_format: ApplePixelFormat,
        allow_frame_reordering: bool,
        max_keyframe_interval: Option<i32>,
        h264_profile: Option<&'static CFString>,
    ) -> Result<Self, MediaError> {
        let codec_type = vt_codec_type(config.codec)?;
        let width = i32::try_from(config.size.width)
            .map_err(|_| MediaError::invalid_config(format!("width {} exceeds i32", config.size.width)))?;
        let height = i32::try_from(config.size.height)
            .map_err(|_| MediaError::invalid_config(format!("height {} exceeds i32", config.size.height)))?;
        let mut sink = Box::new(VtSink::new());
        let sink_ptr: *mut c_void = std::ptr::from_mut(&mut *sink).cast();
        let source_attrs = pixel_attributes(config.size.width, config.size.height, pixel_format);
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged, and the dictionary outlives the call.
        let source_attrs_cf = unsafe { &*core::ptr::from_ref(&*source_attrs).cast::<CFDictionary>() };
        let mut raw_session: *mut VTCompressionSession = std::ptr::null_mut();
        // SAFETY: sink stays pinned on the heap until after invalidate() returns; raw_session is writable.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                width,
                height,
                codec_type,
                None,
                Some(source_attrs_cf),
                None,
                Some(vt_output_callback),
                sink_ptr,
                NonNull::from(&mut raw_session),
            )
        };
        let Some(session_ptr) = NonNull::new(raw_session).filter(|_| status == 0) else {
            return Err(MediaError::native(format!("VTCompressionSessionCreate returned OSStatus {status}")));
        };
        // SAFETY: VTCompressionSessionCreate returned a +1 reference, which CFRetained releases on drop.
        let mut vt = Self { session: unsafe { CFRetained::from_raw(session_ptr) }, sink, invalidated: false };
        vt.configure(config, allow_frame_reordering, max_keyframe_interval, h264_profile)?;
        Ok(vt)
    }

    fn configure(
        &mut self,
        config: &EncoderConfig,
        allow_frame_reordering: bool,
        max_keyframe_interval: Option<i32>,
        h264_profile: Option<&'static CFString>,
    ) -> Result<(), MediaError> {
        let session = &*self.session;
        // SAFETY: VideoToolbox key constants are live static CFStrings.
        unsafe {
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_RealTime,
                CFBoolean::new(false).as_ref(),
                "RealTime",
            )?;
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_AllowFrameReordering,
                CFBoolean::new(allow_frame_reordering).as_ref(),
                "AllowFrameReordering",
            )?;
            let fps_num = CFNumber::new_f64(config.fps.as_f64());
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_ExpectedFrameRate,
                fps_num.as_ref(),
                "ExpectedFrameRate",
            )?;
            match (config.bitrate, config.crf) {
                (Some(bitrate), _) => {
                    let bitrate = i64::try_from(bitrate)
                        .map_err(|_| MediaError::invalid_config(format!("bit rate {bitrate} is too large")))?;
                    let value = CFNumber::new_i64(bitrate);
                    set_vt_property_checked(
                        session,
                        kVTCompressionPropertyKey_AverageBitRate,
                        value.as_ref(),
                        "AverageBitRate",
                    )?;
                }
                (None, Some(crf)) => {
                    let value = CFNumber::new_f32(quality_for_crf(crf));
                    let status = set_vt_property(session, kVTCompressionPropertyKey_Quality, value.as_ref());
                    if status == kVTPropertyNotSupportedErr {
                        // why: software H.264 refuses Quality when hardware encoders are busy, so fall back to bitrate.
                        let default_bps =
                            crate::default_bitrate_bps(config.size.width, config.size.height, config.fps, config.codec);
                        let fallback = CFNumber::new_i64(default_bps as i64);
                        set_vt_property_checked(
                            session,
                            kVTCompressionPropertyKey_AverageBitRate,
                            fallback.as_ref(),
                            "AverageBitRate",
                        )?;
                    } else if status != 0 {
                        return Err(MediaError::native(format!(
                            "VTSessionSetProperty(Quality) returned OSStatus {status}"
                        )));
                    }
                }
                (None, None) => {
                    let default_bps =
                        crate::default_bitrate_bps(config.size.width, config.size.height, config.fps, config.codec);
                    let value = CFNumber::new_i64(default_bps as i64);
                    set_vt_property_checked(
                        session,
                        kVTCompressionPropertyKey_AverageBitRate,
                        value.as_ref(),
                        "AverageBitRate",
                    )?;
                }
            }
            if config.codec == Codec::H264 {
                let profile = h264_profile.unwrap_or(kVTProfileLevel_H264_High_AutoLevel);
                set_vt_property_checked(
                    session,
                    kVTCompressionPropertyKey_ProfileLevel,
                    profile.as_ref(),
                    "ProfileLevel",
                )?;
            }
            if config.codec == Codec::Hevc {
                set_vt_property_checked(
                    session,
                    kVTCompressionPropertyKey_ProfileLevel,
                    kVTProfileLevel_HEVC_Main_AutoLevel.as_ref(),
                    "ProfileLevel",
                )?;
            }
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_ColorPrimaries,
                kCVImageBufferColorPrimaries_ITU_R_709_2.as_ref(),
                "ColorPrimaries",
            )?;
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_TransferFunction,
                kCVImageBufferTransferFunction_ITU_R_709_2.as_ref(),
                "TransferFunction",
            )?;
            set_vt_property_checked(
                session,
                kVTCompressionPropertyKey_YCbCrMatrix,
                kCVImageBufferYCbCrMatrix_ITU_R_709_2.as_ref(),
                "YCbCrMatrix",
            )?;
            if let Some(max_rate) = config.max_rate {
                let bytes_per_sec = i64::try_from((max_rate / 8).max(1))
                    .map_err(|_| MediaError::invalid_config(format!("max rate {max_rate} is too large")))?;
                let limits =
                    CFArray::from_retained_objects(&[CFNumber::new_i64(bytes_per_sec), CFNumber::new_f64(1.0)]);
                let status = set_vt_property(session, kVTCompressionPropertyKey_DataRateLimits, limits.as_ref());
                if status != 0 && status != kVTPropertyNotSupportedErr {
                    return Err(MediaError::native(format!(
                        "VTSessionSetProperty(DataRateLimits) returned OSStatus {status}"
                    )));
                }
            }
            if config.draft {
                let status = set_vt_property(
                    session,
                    kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality,
                    CFBoolean::new(true).as_ref(),
                );
                if status != 0 && status != kVTPropertyNotSupportedErr {
                    return Err(MediaError::native(format!(
                        "VTSessionSetProperty(PrioritizeEncodingSpeedOverQuality) returned OSStatus {status}"
                    )));
                }
            }
            if let Some(interval) = max_keyframe_interval {
                let value = CFNumber::new_i32(interval);
                set_vt_property_checked(
                    session,
                    kVTCompressionPropertyKey_MaxKeyFrameInterval,
                    value.as_ref(),
                    "MaxKeyFrameInterval",
                )?;
            }
            let status = session.prepare_to_encode_frames();
            if status != 0 {
                return Err(MediaError::native(format!(
                    "VTCompressionSessionPrepareToEncodeFrames returned OSStatus {status}"
                )));
            }
        }
        Ok(())
    }

    fn encode(
        &self,
        buffer: &CVPixelBuffer,
        pts: CMTime,
        duration: CMTime,
        force_keyframe: bool,
    ) -> Result<(), MediaError> {
        let props = if force_keyframe {
            // SAFETY: reads CoreVideo/VideoToolbox static key constants.
            let key = unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame };
            let key_ns: &NSString = unsafe { &*core::ptr::from_ref(key).cast::<NSString>() };
            let val: &CFBoolean = CFBoolean::new(true);
            let val_obj: &AnyObject = unsafe { &*core::ptr::from_ref(val).cast::<AnyObject>() };
            Some(dictionary(vec![(key_ns, object(val_obj))]))
        } else {
            None
        };
        let props_cf = props.as_deref().map(|dict| {
            // SAFETY: NSDictionary and CFDictionary are toll-free bridged and `props` outlives the call.
            unsafe { &*core::ptr::from_ref(dict).cast::<CFDictionary>() }
        });
        // SAFETY: buffer is live and retained by VideoToolbox; callback sink stays alive until invalidate().
        let status = unsafe {
            self.session.encode_frame(buffer, pts, duration, props_cf, std::ptr::null_mut(), std::ptr::null_mut())
        };
        if status != 0 {
            return Err(MediaError::native(format!("VTCompressionSessionEncodeFrame returned OSStatus {status}")));
        }
        Ok(())
    }

    fn drain_ready_into(&self, out: &mut Vec<VtSample>) -> Result<(), MediaError> {
        let mut state = lock(&self.sink.queue);
        if let Some(error) = state.error.take() {
            return Err(error);
        }
        if state.dropped > 0 {
            let dropped = state.dropped;
            state.dropped = 0;
            return Err(MediaError::native(format!("VTCompressionSession dropped {dropped} frame(s)")));
        }
        out.clear();
        out.extend(state.samples.drain(..));
        Ok(())
    }

    fn complete_all_into(&self, out: &mut Vec<VtSample>) -> Result<(), MediaError> {
        // SAFETY: kCMTimeInvalid tells VideoToolbox to flush every pending frame before returning.
        let status = unsafe { self.session.complete_frames(kCMTimeInvalid) };
        if status != 0 {
            return Err(MediaError::native(format!("VTCompressionSessionCompleteFrames returned OSStatus {status}")));
        }
        self.drain_ready_into(out)
    }

    fn invalidate(&mut self) {
        if self.invalidated {
            return;
        }
        self.invalidated = true;
        // SAFETY: drains pending callbacks and invalidates before `sink` is dropped.
        unsafe {
            let _ = self.session.complete_frames(kCMTimeInvalid);
            self.session.invalidate();
        }
    }
}

impl Drop for VtSession {
    fn drop(&mut self) {
        self.invalidate();
    }
}

fn vt_codec_type(codec: Codec) -> Result<CMVideoCodecType, MediaError> {
    match codec {
        Codec::H264 => Ok(kCMVideoCodecType_H264),
        Codec::Hevc => Ok(kCMVideoCodecType_HEVC),
        other => Err(MediaError::invalid_config(format!(
            "VTCompressionSession passthrough supports H.264 and HEVC only, not {other}"
        ))),
    }
}

fn set_vt_property(session: &VTCompressionSession, key: &CFString, value: &CFType) -> i32 {
    // SAFETY: session is a live VTCompressionSession; key and value are live CF objects.
    unsafe { VTSessionSetProperty(session.as_ref(), key, Some(value)) }
}

fn set_vt_property_checked(
    session: &VTCompressionSession,
    key: &CFString,
    value: &CFType,
    name: &str,
) -> Result<(), MediaError> {
    let status = set_vt_property(session, key, value);
    if status != 0 {
        return Err(MediaError::native(format!("VTSessionSetProperty({name}) returned OSStatus {status}")));
    }
    Ok(())
}

pub struct VtPassthroughEncoder {
    config: EncoderConfig,
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    sessions: Vec<VtSession>,
    codec_type: CMVideoCodecType,
    pool: ApplePixelPool,
    pool_420v: OnceLock<Option<ApplePixelPool>>,
    audio: Option<audio::AudioFeed>,
    timescale: i32,
    duration: CMTime,
    cancel: AppleCancel,
    gop_frames: Option<u64>,
    frames_submitted: u64,
    samples_appended: u64,
    active_chunk: u64,
    next_chunk_to_open: u64,
    last_params: Option<VtEncodedParams>,
    last_sample: Option<CFRetained<CMSampleBuffer>>,
    cached_slice_params: Option<Option<H264SliceParams>>,
    pskip_state: Option<H264PskipState>,
    ready_scratch: Vec<VtSample>,
    finished: bool,
    video_finished: bool,
}

// SAFETY: built on one thread and moved to the writer thread, which makes every later call.
unsafe impl Send for VtPassthroughEncoder {}

impl VtPassthroughEncoder {
    pub fn supports(config: &EncoderConfig) -> bool {
        matches!(config.codec, Codec::H264 | Codec::Hevc)
            && matches!(config.container(), Ok(Container::Mp4 | Container::Mov))
            && config.pix_fmt.is_none_or(|format| format == config.codec.default_pix_fmt())
    }

    pub fn new(config: EncoderConfig) -> Result<Self, MediaError> {
        guarded("opening the passthrough encoder", || Self::open(config, 1, None, None))
    }

    pub fn new_dual(config: EncoderConfig, gop_frames: u64) -> Result<Self, MediaError> {
        if gop_frames == 0 {
            return Err(MediaError::invalid_config("dual-session gop_frames must be at least 1"));
        }
        guarded("opening the dual passthrough encoder", || Self::open(config, 2, Some(gop_frames), None))
    }

    fn open(
        config: EncoderConfig,
        session_count: usize,
        gop_frames: Option<u64>,
        h264_profile: Option<&'static CFString>,
    ) -> Result<Self, MediaError> {
        config.validate()?;
        check_support(&config)?;
        let codec_type = vt_codec_type(config.codec)?;
        let timescale = media_timescale(config.fps)?;
        let duration = frame_duration(config.fps, timescale);
        let file_type: &AVFileType = match config.container()? {
            Container::Mp4 => constant!(AVFileTypeMPEG4),
            Container::Mov => constant!(AVFileTypeQuickTimeMovie),
            _ => {
                return Err(MediaError::invalid_config(
                    "the native passthrough encoder writes .mp4 and .mov only; use --encoder ffmpeg",
                ));
            }
        };
        reserve_output(&config.output)?;
        let url = NSURL::from_file_path(&config.output).ok_or_else(|| {
            MediaError::invalid_config(format!("output path {} is not a file path", config.output.display()))
        })?;
        // SAFETY: URL and file type are live objects.
        let writer = unsafe { AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type) }
            .map_err(|error| native_error("creating the writer", &error))?;
        // SAFETY: setters called before startWriting.
        unsafe { writer.setShouldOptimizeForNetworkUse(config.faststart) };
        unsafe { writer.setMovieTimeScale(timescale) };

        let video_type = constant!(AVMediaTypeVideo);
        let width = i32::try_from(config.size.width)
            .map_err(|_| MediaError::invalid_config(format!("width {} exceeds i32", config.size.width)))?;
        let height = i32::try_from(config.size.height)
            .map_err(|_| MediaError::invalid_config(format!("height {} exceeds i32", config.size.height)))?;
        let mut raw_hint: *const CMVideoFormatDescription = std::ptr::null();
        // SAFETY: raw_hint is writable; CMVideoFormatDescriptionCreate writes a +1 retained object on status 0.
        let hint_status = unsafe {
            CMVideoFormatDescriptionCreate(None, codec_type, width, height, None, NonNull::from(&mut raw_hint))
        };
        let Some(hint_ptr) = NonNull::new(raw_hint.cast_mut()).filter(|_| hint_status == 0) else {
            return Err(MediaError::native(format!("CMVideoFormatDescriptionCreate returned OSStatus {hint_status}")));
        };
        // SAFETY: CMVideoFormatDescriptionCreate returned a +1 reference.
        let format_hint = unsafe { CFRetained::from_raw(hint_ptr) };
        // why: non-QuickTime containers (MP4) reject passthrough AVAssetWriterInput without a sourceFormatHint.
        // SAFETY: None outputSettings with a matching video format hint configures compressed CMSampleBuffer passthrough.
        let video = unsafe {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings_sourceFormatHint(
                video_type,
                None,
                Some(&format_hint),
            )
        };
        // SAFETY: configured before adding to the writer.
        unsafe { video.setExpectsMediaDataInRealTime(false) };
        unsafe { video.setMediaTimeScale(timescale) };
        // SAFETY: writer has not started yet.
        if !unsafe { writer.canAddInput(&video) } {
            return Err(MediaError::native("AVAssetWriter does not accept the passthrough video input"));
        }
        // SAFETY: canAddInput returned true above.
        unsafe { writer.addInput(&video) };

        let audio = audio::prepare(&writer, &config)?;
        // why: dual-session GOP chunks require DTS == PTS at chunk boundaries so muxed DTS never steps backward.
        let allow_reordering = session_count == 1 && !config.draft && config.gop != Some(1);
        let max_keyframe_interval =
            gop_frames.or_else(|| config.gop.map(u64::from)).map(|n| n.min(i32::MAX as u64) as i32);
        let pixel_format = if config.size.width.is_multiple_of(2) && config.size.height.is_multiple_of(2) {
            ApplePixelFormat::Nv12
        } else {
            ApplePixelFormat::Bgra32
        };
        let mut sessions = Vec::with_capacity(session_count);
        for _ in 0..session_count {
            sessions.push(VtSession::with_profile(
                &config,
                pixel_format,
                allow_reordering,
                max_keyframe_interval,
                h264_profile,
            )?);
        }
        let pool = ApplePixelPool::new(config.size)?;
        let pool_420v = OnceLock::new();
        if pixel_format == ApplePixelFormat::Nv12 {
            let _ = pool_420v.set(ApplePixelPool::new_420v(config.size).ok());
        }

        // SAFETY: startWriting is called once before any append or session.
        if !unsafe { writer.startWriting() } {
            return Err(writer_failure(&writer, "starting the passthrough writer"));
        }
        // SAFETY: called once at zero after startWriting.
        unsafe { writer.startSessionAtSourceTime(CMTime::new(0, timescale)) };

        Ok(Self {
            config,
            writer,
            video,
            sessions,
            codec_type,
            pool,
            pool_420v,
            audio,
            timescale,
            duration,
            cancel: AppleCancel::default(),
            gop_frames,
            frames_submitted: 0,
            samples_appended: 0,
            active_chunk: 0,
            next_chunk_to_open: 0,
            last_params: None,
            last_sample: None,
            cached_slice_params: None,
            pskip_state: None,
            ready_scratch: Vec::new(),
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

    pub fn codec_type(&self) -> CMVideoCodecType {
        self.codec_type
    }

    pub fn timescale(&self) -> i32 {
        self.timescale
    }

    pub fn frame_duration(&self) -> CMTime {
        self.duration
    }

    pub fn last_encoded_params(&self) -> Option<&VtEncodedParams> {
        self.last_params.as_ref()
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn zero_copy_pool(&self) -> Option<ApplePixelPool> {
        Some(self.pool.clone())
    }

    pub fn zero_copy_420v_pool(&self) -> Option<ApplePixelPool> {
        if !(self.config.size.width.is_multiple_of(2) && self.config.size.height.is_multiple_of(2)) {
            return None;
        }
        self.pool_420v.get_or_init(|| ApplePixelPool::new_420v(self.config.size).ok()).clone()
    }

    pub fn append_compressed_sample(&mut self, sample: &CMSampleBuffer) -> Result<(), MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        guarded("appending a compressed sample", || self.append_sample_body(sample))
    }

    pub fn append_pskip_if_supported(&mut self, frame_index: u64) -> Result<bool, MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        guarded("appending a synthesized P_SKIP frame", || self.append_pskip_body(frame_index))
    }

    fn append_pskip_body(&mut self, frame_index: u64) -> Result<bool, MediaError> {
        if self.codec_type != kCMVideoCodecType_H264 {
            return Ok(false);
        }
        self.drain_active_ready()?;
        let (format_desc, last_dts) = match self.last_params.as_ref() {
            Some(params) => (params.format_description.clone(), params.last_dts),
            None => return Ok(false),
        };
        let slice_params = match self.cached_slice_params.as_ref() {
            Some(cached) => cached.clone(),
            None => {
                let parsed = extract_h264_slice_params(&format_desc);
                self.cached_slice_params = Some(parsed.clone());
                parsed
            }
        };
        let Some(slice_params) = slice_params else {
            return Ok(false);
        };
        let pts = frame_time(self.config.fps, self.timescale, frame_index)?;
        if let Some(prev) = last_dts {
            // SAFETY: CMTime::compare only compares values.
            if cmtime_is_numeric(prev) && unsafe { pts.compare(prev) } < 0 {
                return Ok(false);
            }
        }
        if self.pskip_state.is_none() {
            self.pskip_state = self
                .last_sample
                .as_deref()
                .and_then(|sample| parse_sample_buffer_slice_header(sample, &slice_params));
        }
        let Some(state) = self.pskip_state else {
            return Ok(false);
        };
        let nalu = synthesize_avc_pskip_nalu(&slice_params, state.next_frame_num, state.next_poc_lsb);
        let sample = build_avcc_sample_buffer(&nalu, &format_desc, pts, self.duration)?;
        self.append_sample_body_inner(&sample, false)?;
        if slice_params.pic_order_cnt_type == 0 {
            let max_poc_lsb = 1u32 << slice_params.log2_max_pic_order_cnt_lsb;
            self.pskip_state = Some(H264PskipState {
                next_frame_num: state.next_frame_num,
                next_poc_lsb: (state.next_poc_lsb + 2) % max_poc_lsb,
            });
        }
        self.frames_submitted += 1;
        Ok(true)
    }

    fn append_sample_body(&mut self, sample: &CMSampleBuffer) -> Result<(), MediaError> {
        self.append_sample_body_inner(sample, true)
    }

    fn append_sample_body_inner(&mut self, sample: &CMSampleBuffer, track_slice: bool) -> Result<(), MediaError> {
        // SAFETY: reads metadata from a live CMSampleBuffer.
        let pts = unsafe { sample.presentation_time_stamp() };
        let dts = unsafe { sample.decode_time_stamp() };
        let order_ts = if cmtime_is_numeric(dts) { dts } else { pts };
        if let Some(prev) = self.last_params.as_ref().and_then(|p| p.last_dts)
            && cmtime_is_numeric(order_ts)
            && cmtime_is_numeric(prev)
            // SAFETY: CMTime::compare only compares values.
            && unsafe { order_ts.compare(prev) } < 0
        {
            return Err(MediaError::native("compressed sample DTS stepped backward"));
        }
        let mut quiet_since = Instant::now();
        loop {
            self.check_running("waiting for the passthrough video input")?;
            let progressed = self.feed_audio()?;
            // SAFETY: reads the video input's readiness.
            if unsafe { self.video.isReadyForMoreMediaData() } {
                // SAFETY: writer is writing and input is ready; appendSampleBuffer retains the sample.
                if !unsafe { self.video.appendSampleBuffer(sample) } {
                    return Err(writer_failure(&self.writer, "appending a compressed video sample"));
                }
                if let Some(desc) = unsafe { sample.format_description() } {
                    let same_desc = self.last_params.as_ref().is_some_and(|params| {
                        core::ptr::eq(&*params.format_description, &*desc)
                    });
                    if !same_desc {
                        self.cached_slice_params = None;
                    }
                    self.last_params = Some(VtEncodedParams {
                        codec_type: self.codec_type,
                        format_description: desc,
                        last_pts: cmtime_is_numeric(pts).then_some(pts),
                        last_dts: cmtime_is_numeric(order_ts).then_some(order_ts),
                    });
                } else if let Some(params) = self.last_params.as_mut() {
                    if cmtime_is_numeric(pts) {
                        params.last_pts = Some(pts);
                    }
                    if cmtime_is_numeric(order_ts) {
                        params.last_dts = Some(order_ts);
                    }
                }
                if track_slice && self.codec_type == kCMVideoCodecType_H264 {
                    self.pskip_state = None;
                    // SAFETY: `sample` is a live CMSampleBuffer retained lazily so normal encodes skip H.264 bitstream copies.
                    self.last_sample = Some(unsafe { CFRetained::retain(NonNull::from(sample)) });
                }
                self.samples_appended += 1;
                return Ok(());
            }
            if progressed {
                quiet_since = Instant::now();
            } else {
                check_stall(quiet_since, "a compressed video sample")?;
                thread::sleep(POLL);
            }
        }
    }

    pub fn write_frame(&mut self, frame: &Frame) -> Result<(), MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        if self.frames_submitted >= self.config.frames {
            return Err(MediaError::writer(format!(
                "frame {} exceeds the configured {} frames",
                self.frames_submitted, self.config.frames
            )));
        }
        if frame.size() != self.config.size {
            return Err(MediaError::invalid_frame(format!("frame is {}, expected {}", frame.size(), self.config.size)));
        }
        let index = self.frames_submitted;
        let pts = frame_time(self.config.fps, self.timescale, index)?;
        guarded("writing a passthrough video frame", || self.write_frame_body(frame, index, pts))?;
        self.frames_submitted += 1;
        Ok(())
    }

    fn write_frame_body(&mut self, frame: &Frame, index: u64, pts: CMTime) -> Result<(), MediaError> {
        self.check_running("encoding a video frame")?;
        let count = self.sessions.len() as u64;
        let (chunk_idx, force_keyframe) = match self.gop_frames {
            Some(gop) if count > 1 => (index / gop, index.is_multiple_of(gop)),
            _ => (0, index == 0),
        };
        if count > 1 && chunk_idx >= self.next_chunk_to_open {
            if chunk_idx >= self.active_chunk + count {
                self.flush_active_chunk()?;
            }
            self.next_chunk_to_open = chunk_idx + 1;
        }
        let worker = (chunk_idx % count) as usize;
        let buffer = match frame.apple_pixel_buffer() {
            Some(painted) => {
                painted.wait_gpu().map_err(MediaError::native)?;
                painted.buffer.clone()
            }
            None if frame.layout() == FrameLayout::Nv12 => {
                let pool = self
                    .zero_copy_420v_pool()
                    .ok_or_else(|| MediaError::native("420v pixel buffer pool is unavailable"))?;
                let buffer = pool.checkout()?.buffer;
                {
                    let lock = PixelLock::new(&buffer, CVPixelBufferLockFlags(0))?;
                    fill_nv12(&lock, frame)?;
                }
                buffer
            }
            None => {
                let buffer = self.pool.checkout()?.buffer;
                {
                    let lock = PixelLock::new(&buffer, CVPixelBufferLockFlags(0))?;
                    fill(&lock, frame, Alpha::Opaque)?;
                }
                buffer
            }
        };
        attach_tags(&buffer, Alpha::Opaque);
        self.sessions[worker].encode(&buffer, pts, self.duration, force_keyframe)?;
        self.drain_active_ready()?;
        Ok(())
    }

    fn drain_active_ready(&mut self) -> Result<(), MediaError> {
        let worker = (self.active_chunk as usize) % self.sessions.len();
        let mut ready = std::mem::take(&mut self.ready_scratch);
        let result = (|| -> Result<(), MediaError> {
            self.sessions[worker].drain_ready_into(&mut ready)?;
            for sample in ready.drain(..) {
                self.append_sample_body(&sample.0)?;
            }
            Ok(())
        })();
        ready.clear();
        self.ready_scratch = ready;
        result
    }

    fn flush_active_chunk(&mut self) -> Result<(), MediaError> {
        let worker = (self.active_chunk as usize) % self.sessions.len();
        let mut ready = std::mem::take(&mut self.ready_scratch);
        let result = (|| -> Result<(), MediaError> {
            self.sessions[worker].complete_all_into(&mut ready)?;
            for sample in ready.drain(..) {
                self.append_sample_body(&sample.0)?;
            }
            Ok(())
        })();
        ready.clear();
        self.ready_scratch = ready;
        result?;
        self.active_chunk += 1;
        Ok(())
    }

    fn feed_audio(&mut self) -> Result<bool, MediaError> {
        match self.audio.as_mut() {
            Some(feed) => feed.feed(&self.writer),
            None => Ok(false),
        }
    }

    pub fn finish(mut self) -> Result<EncodeSummary, MediaError> {
        guarded("finishing the passthrough video", || self.finish_body())?;
        if let Some(projection) = self.config.spherical {
            crate::mp4::inject_spherical_metadata(&self.config.output, projection)?;
        }
        let bytes = std::fs::metadata(&self.config.output)
            .map_err(|error| MediaError::io(format!("stat {}", self.config.output.display()), error))?
            .len();
        Ok(EncodeSummary {
            output: self.config.output.clone(),
            frames: self.samples_appended,
            duration_s: self.config.duration_s(),
            bytes,
        })
    }

    fn finish_body(&mut self) -> Result<(), MediaError> {
        self.check_running("finishing the passthrough video")?;
        if self.frames_submitted != self.config.frames {
            self.abandon();
            return Err(MediaError::writer(format!(
                "the encoder received {} of {} frames",
                self.frames_submitted, self.config.frames
            )));
        }
        let target_chunks = if self.sessions.len() > 1 { self.next_chunk_to_open } else { self.active_chunk + 1 };
        while self.active_chunk < target_chunks {
            self.flush_active_chunk()?;
        }
        for session in &mut self.sessions {
            session.invalidate();
        }
        self.last_sample = None;
        self.mark_video_finished()?;
        self.drain_audio()?;
        self.finished = true;
        finish_writer(&self.writer, &self.config.output, &self.cancel)
    }

    fn mark_video_finished(&mut self) -> Result<(), MediaError> {
        if self.video_finished {
            return Ok(());
        }
        self.check_running("finishing the passthrough video input")?;
        self.video_finished = true;
        // SAFETY: writer is writing and input is marked once.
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

    fn check_running(&mut self, context: &str) -> Result<(), MediaError> {
        if self.cancel.is_cancelled() {
            self.abandon();
            return Err(MediaError::writer("the encode was cancelled"));
        }
        // SAFETY: reads writer state on the owning thread.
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
        for session in &mut self.sessions {
            session.invalidate();
        }
        self.last_sample = None;
        // SAFETY: reads writer state and cancels only while writing.
        if unsafe { self.writer.status() } == AVAssetWriterStatus::Writing {
            unsafe { self.writer.cancelWriting() };
        }
    }
}

impl Drop for VtPassthroughEncoder {
    fn drop(&mut self) {
        let _ = guarded("closing the passthrough encoder", || {
            self.abandon();
            Ok(())
        });
    }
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
    Err(MediaError::native(format!(
        "the encoder stalled: neither input accepted data for {} s while waiting for {waiting_for}",
        STALL_LIMIT.as_secs()
    )))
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
            let default_bps =
                crate::default_bitrate_bps(config.size.width, config.size.height, config.fps, config.codec);
            entries
                .push((constant!(AVVideoAverageBitRateKey), number(NSNumber::numberWithLongLong(default_bps as i64))));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplePixelFormat {
    Bgra32,
    Nv12,
}

impl ApplePixelFormat {
    fn os_type(self) -> u32 {
        match self {
            Self::Bgra32 => kCVPixelFormatType_32BGRA,
            Self::Nv12 => kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        }
    }

    pub fn is_420v(self) -> bool {
        matches!(self, Self::Nv12)
    }
}

fn pixel_attributes(width: u32, height: u32, format: ApplePixelFormat) -> Retained<NSDictionary<NSString, AnyObject>> {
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
        (key(format_key), number(NSNumber::numberWithUnsignedInt(format.os_type()))),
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
            Err(MediaError::native(format!("{context}: {reason}")))
        })
    })
}

pub(super) fn native_error(context: &str, error: &NSError) -> MediaError {
    let (description, domain, code) = (error.localizedDescription(), error.domain(), error.code());
    MediaError::native(format!("{context}: {description} ({domain} error {code})"))
}

pub(super) fn writer_failure(writer: &AVAssetWriter, context: &str) -> MediaError {
    // SAFETY: reads of the writer's state.
    let (error, status) = unsafe { (writer.error(), writer.status()) };
    match error {
        Some(error) => native_error(context, &error),
        None => MediaError::native(format!("{context}: AVAssetWriter status is {}", status_name(status))),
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
        return Err(MediaError::native(format!("CVPixelBufferPoolCreatePixelBuffer returned {status}")));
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
            return Err(MediaError::native(format!("CVPixelBufferLockBaseAddress returned {status}")));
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
pub struct ApplePixelPool {
    pool: CFRetained<CVPixelBufferPool>,
    format: ApplePixelFormat,
}

// SAFETY: CoreVideo pools are thread-safe CF objects; any thread may create buffers from one.
unsafe impl Send for ApplePixelPool {}
// SAFETY: as above; the pool is only read through CoreVideo calls.
unsafe impl Sync for ApplePixelPool {}

impl ApplePixelPool {
    // why: AVFoundation can free the pool its adaptor offers on another thread while that pool is being read.
    pub fn new(size: FrameSize) -> Result<Self, MediaError> {
        Self::with_format(size, ApplePixelFormat::Bgra32)
    }

    pub fn new_420v(size: FrameSize) -> Result<Self, MediaError> {
        if !(size.width.is_multiple_of(2) && size.height.is_multiple_of(2)) {
            return Err(MediaError::invalid_frame(format!("420v needs an even width and height, got {size}")));
        }
        Self::with_format(size, ApplePixelFormat::Nv12)
    }

    pub fn with_format(size: FrameSize, format: ApplePixelFormat) -> Result<Self, MediaError> {
        if format.is_420v() && !(size.width.is_multiple_of(2) && size.height.is_multiple_of(2)) {
            return Err(MediaError::invalid_frame(format!("420v needs an even width and height, got {size}")));
        }
        let attributes = pixel_attributes(size.width, size.height, format);
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged, and the dictionary outlives the call.
        let attributes = unsafe { &*core::ptr::from_ref(&*attributes).cast::<CFDictionary>() };
        let mut created: *mut CVPixelBufferPool = std::ptr::null_mut();
        // SAFETY: the attributes hold CoreVideo's keys and values, and the out pointer is valid for one write.
        let status = unsafe { CVPixelBufferPool::create(None, None, Some(attributes), NonNull::from(&mut created)) };
        let Some(pool) = NonNull::new(created).filter(|_| status == 0) else {
            return Err(MediaError::native(format!("CVPixelBufferPoolCreate returned {status}")));
        };
        // SAFETY: a pool created above with a +1 retain count, which CFRetained takes over.
        Ok(Self { pool: unsafe { CFRetained::from_raw(pool) }, format })
    }

    pub fn format(&self) -> ApplePixelFormat {
        self.format
    }

    pub fn is_420v(&self) -> bool {
        self.format.is_420v()
    }

    pub fn checkout(&self) -> Result<ApplePixelBuffer, MediaError> {
        new_pixel_buffer(&self.pool).map(|buffer| ApplePixelBuffer {
            buffer,
            ready: AtomicBool::new(true),
            gpu_wait: Mutex::new(GpuWaitState::Ready),
        })
    }
}

type GpuWaitFn = Box<dyn FnOnce() -> Result<(), String> + Send>;

enum GpuWaitState {
    Ready,
    Pending(GpuWaitFn),
    Failed(String),
}

pub struct ApplePixelBuffer {
    buffer: CFRetained<CVPixelBuffer>,
    ready: AtomicBool,
    gpu_wait: Mutex<GpuWaitState>,
}

// SAFETY: CVPixelBuffer is a refcounted CF object whose pixels are only accessed under lock or before handoff.
unsafe impl Send for ApplePixelBuffer {}
// SAFETY: as above; shared access only reads under a read-only lock.
unsafe impl Sync for ApplePixelBuffer {}

impl ApplePixelBuffer {
    pub fn set_gpu_wait(&self, wait: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let mut state = lock(&self.gpu_wait);
        *state = GpuWaitState::Pending(Box::new(wait));
        self.ready.store(false, Ordering::Release);
    }

    pub fn wait_gpu(&self) -> Result<(), String> {
        if self.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut state = lock(&self.gpu_wait);
        match std::mem::replace(&mut *state, GpuWaitState::Ready) {
            GpuWaitState::Ready => {
                self.ready.store(true, Ordering::Release);
                Ok(())
            }
            GpuWaitState::Failed(message) => {
                *state = GpuWaitState::Failed(message.clone());
                Err(message)
            }
            GpuWaitState::Pending(wait) => match wait() {
                Ok(()) => {
                    self.ready.store(true, Ordering::Release);
                    Ok(())
                }
                Err(message) => {
                    *state = GpuWaitState::Failed(message.clone());
                    Err(message)
                }
            },
        }
    }

    pub fn io_surface(&self) -> Option<CFRetained<IOSurfaceRef>> {
        CVPixelBufferGetIOSurface(Some(&self.buffer))
    }

    pub fn plane_io_surface(&self, plane: usize) -> Option<CFRetained<IOSurfaceRef>> {
        let count = self.plane_count();
        if (count == 0 && plane == 0) || plane < count { self.io_surface() } else { None }
    }

    pub fn pixel_format(&self) -> u32 {
        CVPixelBufferGetPixelFormatType(&self.buffer)
    }

    pub fn format(&self) -> Option<ApplePixelFormat> {
        match self.pixel_format() {
            format if format == kCVPixelFormatType_32BGRA => Some(ApplePixelFormat::Bgra32),
            format if format == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange => Some(ApplePixelFormat::Nv12),
            _ => None,
        }
    }

    pub fn is_420v(&self) -> bool {
        self.pixel_format() == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
    }

    pub fn plane_count(&self) -> usize {
        CVPixelBufferGetPlaneCount(&self.buffer)
    }

    pub fn plane_size(&self, plane: usize) -> Option<FrameSize> {
        if plane >= self.plane_count() {
            return None;
        }
        Some(FrameSize::new(
            CVPixelBufferGetWidthOfPlane(&self.buffer, plane) as u32,
            CVPixelBufferGetHeightOfPlane(&self.buffer, plane) as u32,
        ))
    }

    pub fn size(&self) -> FrameSize {
        FrameSize::new(CVPixelBufferGetWidth(&self.buffer) as u32, CVPixelBufferGetHeight(&self.buffer) as u32)
    }

    pub(crate) fn straight_rgba(&self) -> Result<Vec<u8>, MediaError> {
        if self.is_420v() {
            return Err(MediaError::native("cannot read straight RGBA directly from a 420v biplanar pixel buffer"));
        }
        self.wait_gpu().map_err(MediaError::native)?;
        let lock = PixelLock::new(&self.buffer, CVPixelBufferLockFlags::ReadOnly)?;
        let (width, height) = (CVPixelBufferGetWidth(lock.buffer), CVPixelBufferGetHeight(lock.buffer));
        let stride = CVPixelBufferGetBytesPerRow(lock.buffer);
        let base = CVPixelBufferGetBaseAddress(lock.buffer);
        if base.is_null() || stride < width * 4 {
            return Err(MediaError::native("the pixel buffer has no readable pixels"));
        }
        let mut rgba = vec![0u8; width * height * 4];
        for (y, target) in rgba.chunks_exact_mut(width * 4).enumerate() {
            // SAFETY: the buffer is locked, so `base` is valid for `height` rows of `stride` bytes, `stride >= width * 4`.
            let source = unsafe { std::slice::from_raw_parts(base.cast::<u8>().add(y * stride), width * 4) };
            straight_from_premultiplied_bgra(source, target);
        }
        Ok(rgba)
    }

    pub(crate) fn nv12_bytes(&self) -> Result<Vec<u8>, MediaError> {
        if !self.is_420v() {
            return Err(MediaError::native("cannot read NV12 planes from a non-420v pixel buffer"));
        }
        self.wait_gpu().map_err(MediaError::native)?;
        let lock = PixelLock::new(&self.buffer, CVPixelBufferLockFlags::ReadOnly)?;
        let (width, height) = (CVPixelBufferGetWidth(lock.buffer), CVPixelBufferGetHeight(lock.buffer));
        if !(width.is_multiple_of(2) && height.is_multiple_of(2)) || CVPixelBufferGetPlaneCount(lock.buffer) < 2 {
            return Err(MediaError::native("the 420v pixel buffer is missing its Y or UV plane"));
        }
        let y_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 0);
        let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 1);
        let y_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 0);
        let uv_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 1);
        if y_base.is_null() || uv_base.is_null() || y_stride < width || uv_stride < width {
            return Err(MediaError::native("the 420v pixel buffer has no readable planes"));
        }
        let uv_height = height / 2;
        let y_len = width * height;
        let mut nv12 = vec![0u8; y_len + width * uv_height];
        for (row, target) in nv12[..y_len].chunks_exact_mut(width).enumerate() {
            // SAFETY: the buffer is locked, so `y_base` is valid for `height` rows of `y_stride` bytes.
            let source = unsafe { std::slice::from_raw_parts(y_base.cast::<u8>().add(row * y_stride), width) };
            target.copy_from_slice(source);
        }
        for (row, target) in nv12[y_len..].chunks_exact_mut(width).enumerate() {
            // SAFETY: the buffer is locked, so `uv_base` is valid for `uv_height` rows of `uv_stride` bytes.
            let source = unsafe { std::slice::from_raw_parts(uv_base.cast::<u8>().add(row * uv_stride), width) };
            target.copy_from_slice(source);
        }
        Ok(nv12)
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
        return Err(MediaError::native(format!(
            "the pixel buffer ({width}x{height}, stride {stride}) does not match the frame {size}"
        )));
    }
    if row == 0 || height == 0 {
        return Ok(());
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: NEON is enabled and the size/stride checks ensure `base` covers `height` rows disjoint from `frame.data()`.
        unsafe { simd_neon::fill(frame.data(), base.cast::<u8>(), row, height, stride, alpha) };
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    for (y, source) in frame.data().chunks_exact(row).enumerate() {
        // SAFETY: buffer is locked across `height` rows of `stride` bytes and no other reference aliases this row.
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
            // SAFETY: caller guarantees `base` spans `height` rows of `stride >= row` bytes disjoint from `rgba`.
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

fn fill_nv12(lock: &PixelLock<'_>, frame: &Frame) -> Result<(), MediaError> {
    let buffer = lock.buffer;
    let size = frame.size();
    let width = size.width as usize;
    let height = size.height as usize;
    if CVPixelBufferGetPlaneCount(buffer) < 2
        || CVPixelBufferGetWidth(buffer) != width
        || CVPixelBufferGetHeight(buffer) != height
    {
        return Err(MediaError::native("the 420v pixel buffer does not match the frame size"));
    }
    let y_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0);
    let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1);
    let y_base = CVPixelBufferGetBaseAddressOfPlane(buffer, 0);
    let uv_base = CVPixelBufferGetBaseAddressOfPlane(buffer, 1);
    let uv_height = height / 2;
    let y_len = width * height;
    let expected = y_len + width * uv_height;
    if y_base.is_null()
        || uv_base.is_null()
        || y_stride < width
        || uv_stride < width
        || frame.data().len() != expected
    {
        return Err(MediaError::native("the 420v pixel buffer has invalid plane layout"));
    }
    let data = frame.data();
    for (row, src) in data[..y_len].chunks_exact(width).enumerate() {
        // SAFETY: buffer is locked across `height` rows of `y_stride >= width` bytes.
        let dst = unsafe { std::slice::from_raw_parts_mut(y_base.cast::<u8>().add(row * y_stride), width) };
        dst.copy_from_slice(src);
    }
    for (row, src) in data[y_len..].chunks_exact(width).enumerate() {
        // SAFETY: buffer is locked across `uv_height` rows of `uv_stride >= width` bytes.
        let dst = unsafe { std::slice::from_raw_parts_mut(uv_base.cast::<u8>().add(row * uv_stride), width) };
        dst.copy_from_slice(src);
    }
    Ok(())
}

struct SyncTags(CFRetained<CFDictionary>);

// SAFETY: `SyncTags` holds an immutable CFDictionary of static CoreVideo CFString constants.
unsafe impl Send for SyncTags {}
// SAFETY: immutable CFDictionary lookups are thread-safe.
unsafe impl Sync for SyncTags {}

fn cached_tags(alpha: Alpha) -> &'static CFDictionary {
    static OPAQUE: OnceLock<SyncTags> = OnceLock::new();
    static STRAIGHT: OnceLock<SyncTags> = OnceLock::new();
    static PREMUL: OnceLock<SyncTags> = OnceLock::new();
    let slot = match alpha {
        Alpha::Opaque => &OPAQUE,
        Alpha::Straight => &STRAIGHT,
        Alpha::Premultiplied => &PREMUL,
    };
    &slot
        .get_or_init(|| {
            // SAFETY: CoreVideo attachment keys and values are immutable static CFStrings.
            let dict = unsafe {
                let k0 = kCVImageBufferColorPrimariesKey;
                let v0 = kCVImageBufferColorPrimaries_ITU_R_709_2;
                let k1 = kCVImageBufferTransferFunctionKey;
                let v1 = kCVImageBufferTransferFunction_ITU_R_709_2;
                let k2 = kCVImageBufferYCbCrMatrixKey;
                let v2 = kCVImageBufferYCbCrMatrix_ITU_R_709_2;
                match alpha {
                    Alpha::Opaque => CFDictionary::<CFString, CFString>::from_slices(&[k0, k1, k2], &[v0, v1, v2]),
                    Alpha::Straight => CFDictionary::<CFString, CFString>::from_slices(
                        &[k0, k1, k2, kCVImageBufferAlphaChannelModeKey],
                        &[v0, v1, v2, kCVImageBufferAlphaChannelMode_StraightAlpha],
                    ),
                    Alpha::Premultiplied => CFDictionary::<CFString, CFString>::from_slices(
                        &[k0, k1, k2, kCVImageBufferAlphaChannelModeKey],
                        &[v0, v1, v2, kCVImageBufferAlphaChannelMode_PremultipliedAlpha],
                    ),
                }
            };
            // SAFETY: widening typed CFDictionary<CFString, CFString> to opaque CFDictionary preserves representation.
            SyncTags(unsafe { CFRetained::cast_unchecked::<CFDictionary>(dict) })
        })
        .0
}

fn attach_tags(buffer: &CVPixelBuffer, alpha: Alpha) {
    // SAFETY: CoreVideo attachment keys are immutable static CFStrings.
    let already_tagged = unsafe {
        buffer.has_attachment(kCVImageBufferColorPrimariesKey)
            && (alpha == Alpha::Opaque || buffer.has_attachment(kCVImageBufferAlphaChannelModeKey))
    };
    if already_tagged {
        return;
    }
    // SAFETY: cached_tags holds immutable static CoreVideo color/alpha tags; ShouldPropagate keeps them on the buffer.
    unsafe { buffer.set_attachments(cached_tags(alpha), CVAttachmentMode::ShouldPropagate) };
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
                let lock = PixelLock::new(&buffer.buffer, CVPixelBufferLockFlags(0)).unwrap();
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
        assert!(encoder.zero_copy_420v_pool().is_none());
    }

    #[test]
    fn nv12_420v_pool_creates_biplanar_iosurface_buffers() {
        let size = FrameSize::new(64, 48);
        assert!(ApplePixelPool::new_420v(FrameSize::new(63, 48)).is_err());
        assert!(ApplePixelPool::new_420v(FrameSize::new(64, 47)).is_err());
        let pool = ApplePixelPool::new_420v(size).unwrap();
        assert_eq!(pool.format(), ApplePixelFormat::Nv12);
        assert!(pool.is_420v());
        let buffer = pool.checkout().unwrap();
        assert!(buffer.is_420v());
        assert_eq!(buffer.format(), Some(ApplePixelFormat::Nv12));
        assert_eq!(buffer.pixel_format(), kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
        assert_eq!(buffer.size(), size);
        assert_eq!(buffer.plane_count(), 2);
        assert_eq!(buffer.plane_size(0), Some(FrameSize::new(64, 48)));
        assert_eq!(buffer.plane_size(1), Some(FrameSize::new(32, 24)));
        assert_eq!(buffer.plane_size(2), None);
        assert!(buffer.io_surface().is_some());
        assert!(buffer.plane_io_surface(0).is_some());
        assert!(buffer.plane_io_surface(1).is_some());
        assert!(buffer.plane_io_surface(2).is_none());
        assert!(buffer.straight_rgba().is_err());
        assert_eq!(buffer.nv12_bytes().unwrap().len(), size.pixel_count() * 3 / 2);
    }

    #[test]
    fn nv12_420v_frame_from_pool_reads_planes_and_appends_to_h264() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("zero-copy-420v.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 6, Codec::H264);
        let mut encoder = AppleEncoder::new(config).unwrap();
        let bgra_pool = encoder.zero_copy_pool().expect("an opaque codec lends its 32BGRA pool");
        assert!(!bgra_pool.is_420v());
        let pool = encoder.zero_copy_420v_pool().expect("an even opaque codec lends its 420v pool");
        assert!(pool.is_420v());
        let (width, height) = (size.width as usize, size.height as usize);
        for index in 0..6u8 {
            let y_val = 16u8.saturating_add(index * 30);
            let u_val = 128u8.wrapping_add(index * 10);
            let v_val = 128u8.wrapping_sub(index * 10);
            let buffer = pool.checkout().unwrap();
            {
                let lock = PixelLock::new(&buffer.buffer, CVPixelBufferLockFlags(0)).unwrap();
                let y_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 0);
                let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 1);
                let y_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 0).cast::<u8>();
                let uv_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 1).cast::<u8>();
                for row in 0..height {
                    // SAFETY: the buffer is locked for writing and `y_stride >= width`.
                    let dst = unsafe { std::slice::from_raw_parts_mut(y_base.add(row * y_stride), width) };
                    dst.fill(y_val);
                }
                for row in 0..(height / 2) {
                    // SAFETY: the buffer is locked for writing and `uv_stride >= width`.
                    let dst = unsafe { std::slice::from_raw_parts_mut(uv_base.add(row * uv_stride), width) };
                    for pair in dst.as_chunks_mut::<2>().0 {
                        *pair = [u_val, v_val];
                    }
                }
            }
            let frame = Frame::from_apple_pixel_buffer(buffer);
            assert_eq!(frame.layout(), crate::FrameLayout::Nv12);
            assert_eq!(frame.byte_len(), width * height * 3 / 2);
            let data = frame.data();
            assert!(data[..width * height].iter().all(|&b| b == y_val));
            assert!(data[width * height..].as_chunks::<2>().0.iter().all(|&p| p == [u_val, v_val]));
            encoder.write_frame(&frame).unwrap();
        }
        encoder.finish().unwrap();
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 6);
    }

    fn fill_nv12_solid(pool: &ApplePixelPool, size: FrameSize, y: u8, u: u8, v: u8) -> ApplePixelBuffer {
        let (width, height) = (size.width as usize, size.height as usize);
        let buffer = pool.checkout().unwrap();
        {
            let lock = PixelLock::new(&buffer.buffer, CVPixelBufferLockFlags(0)).unwrap();
            let y_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 0);
            let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(lock.buffer, 1);
            let y_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 0).cast::<u8>();
            let uv_base = CVPixelBufferGetBaseAddressOfPlane(lock.buffer, 1).cast::<u8>();
            for row in 0..height {
                // SAFETY: the buffer is locked for writing and `y_stride >= width`.
                let dst = unsafe { std::slice::from_raw_parts_mut(y_base.add(row * y_stride), width) };
                dst.fill(y);
            }
            for row in 0..(height / 2) {
                // SAFETY: the buffer is locked for writing and `uv_stride >= width`.
                let dst = unsafe { std::slice::from_raw_parts_mut(uv_base.add(row * uv_stride), width) };
                for pair in dst.as_chunks_mut::<2>().0 {
                    *pair = [u, v];
                }
            }
        }
        buffer
    }

    #[test]
    fn vt_passthrough_encodes_420v_buffers_to_mp4() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("vt-passthrough.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 10, Codec::H264);
        assert!(VtPassthroughEncoder::supports(&config));
        let mut encoder = VtPassthroughEncoder::new(config).unwrap();
        assert_eq!(encoder.session_count(), 1);
        assert_eq!(encoder.codec_type(), kCMVideoCodecType_H264);
        let pool = encoder.zero_copy_420v_pool().expect("even H.264 lends a 420v pool");
        for index in 0..10u8 {
            let buffer = fill_nv12_solid(&pool, size, 16u8.saturating_add(index * 20), 128, 128);
            let frame = Frame::from_apple_pixel_buffer(buffer);
            encoder.write_frame(&frame).unwrap();
        }
        let summary = encoder.finish().unwrap();
        assert_eq!(summary.frames, 10);
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 10);
    }

    #[test]
    fn vt_passthrough_wires_gop_max_rate_and_draft_settings() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("vt-draft-gop-maxrate.mp4");
        let mut config = EncoderConfig::new(&output, size, Fps::new(30, 1), 8, Codec::H264);
        config.gop = Some(4);
        config.max_rate = Some(4_000_000);
        config.draft = true;
        let mut encoder = VtPassthroughEncoder::new(config).unwrap();
        let pool = encoder.zero_copy_420v_pool().unwrap();
        for index in 0..8u8 {
            let buffer = fill_nv12_solid(&pool, size, 30u8.saturating_add(index * 20), 128, 128);
            encoder.write_frame(&Frame::from_apple_pixel_buffer(buffer)).unwrap();
        }
        let summary = encoder.finish().unwrap();
        assert_eq!(summary.frames, 8);
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 8);
    }

    #[test]
    fn vt_dual_session_preserves_frame_order_and_count() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("vt-dual.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 18, Codec::H264);
        let mut encoder = VtPassthroughEncoder::new_dual(config, 4).unwrap();
        assert_eq!(encoder.session_count(), 2);
        let pool = encoder.zero_copy_420v_pool().expect("even H.264 lends a 420v pool");
        for index in 0..18u8 {
            let buffer = fill_nv12_solid(&pool, size, 20u8.saturating_add(index * 12), 120, 136);
            let frame = Frame::from_apple_pixel_buffer(buffer);
            encoder.write_frame(&frame).unwrap();
        }
        assert!(encoder.last_encoded_params().is_some());
        let summary = encoder.finish().unwrap();
        assert_eq!(summary.frames, 18);
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 18);
    }

    #[test]
    fn h264_pskip_bitstream_parses_baseline_sps_pps_and_synthesizes_nalu() {
        let mut sps_writer = BitWriter::new();
        sps_writer.write_bits(66, 8);
        sps_writer.write_bits(0xC0, 8);
        sps_writer.write_bits(30, 8);
        sps_writer.write_ue(0);
        sps_writer.write_ue(0);
        sps_writer.write_ue(0);
        sps_writer.write_ue(0);
        sps_writer.write_ue(1);
        sps_writer.write_bit(0);
        sps_writer.write_ue(3);
        sps_writer.write_ue(2);
        sps_writer.write_bit(1);
        let sps_ebsp = insert_emulation_prevention(&sps_writer.into_rbsp());
        let mut sps = vec![0x67];
        sps.extend_from_slice(&sps_ebsp);

        let mut pps_writer = BitWriter::new();
        pps_writer.write_ue(0);
        pps_writer.write_ue(0);
        pps_writer.write_bit(0);
        pps_writer.write_bit(0);
        pps_writer.write_ue(0);
        pps_writer.write_ue(0);
        pps_writer.write_ue(0);
        pps_writer.write_bit(0);
        pps_writer.write_bits(0, 2);
        pps_writer.write_se(0);
        pps_writer.write_se(0);
        pps_writer.write_se(0);
        pps_writer.write_bit(1);
        pps_writer.write_bit(0);
        pps_writer.write_bit(0);
        let pps_ebsp = insert_emulation_prevention(&pps_writer.into_rbsp());
        let mut pps = vec![0x68];
        pps.extend_from_slice(&pps_ebsp);

        let params = parse_h264_sps_pps(&sps, &pps, 4).expect("baseline CAVLC SPS/PPS parses");
        assert_eq!(params.sps_id, 0);
        assert_eq!(params.pps_id, 0);
        assert_eq!(params.log2_max_frame_num, 4);
        assert_eq!(params.pic_order_cnt_type, 0);
        assert_eq!(params.log2_max_pic_order_cnt_lsb, 4);
        assert_eq!(params.total_mbs, 12);
        assert!(params.deblocking_filter_control_present);

        let nalu = synthesize_avc_pskip_nalu(&params, 1, 2);
        assert_eq!(nalu[0], 0x01);
        let rbsp = strip_emulation_prevention(&nalu[1..]);
        let mut reader = BitReader::new(&rbsp);
        assert_eq!(reader.read_ue(), Some(0));
        assert_eq!(reader.read_ue(), Some(0));
        assert_eq!(reader.read_ue(), Some(0));
        assert_eq!(reader.read_bits(4), Some(1));
        assert_eq!(reader.read_bits(4), Some(2));
        assert_eq!(reader.read_bit(), Some(0));
        assert_eq!(reader.read_bit(), Some(0));
        assert_eq!(reader.read_se(), Some(0));
        assert_eq!(reader.read_ue(), Some(0));
        assert_eq!(reader.read_se(), Some(0));
        assert_eq!(reader.read_se(), Some(0));
        assert_eq!(reader.read_ue(), Some(12));
        assert_eq!(reader.read_bit(), Some(1));

        let mut cabac_pps_writer = BitWriter::new();
        cabac_pps_writer.write_ue(0);
        cabac_pps_writer.write_ue(0);
        cabac_pps_writer.write_bit(1);
        let cabac_ebsp = insert_emulation_prevention(&cabac_pps_writer.into_rbsp());
        let mut cabac_pps = vec![0x68];
        cabac_pps.extend_from_slice(&cabac_ebsp);
        assert!(parse_h264_sps_pps(&sps, &cabac_pps, 4).is_none());
    }

    #[test]
    fn vt_pskip_falls_back_without_prior_frame_and_on_cabac_high_profile() {
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("vt-pskip-fallback.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 2, Codec::H264);
        let mut encoder = VtPassthroughEncoder::new(config).unwrap();
        assert!(!encoder.append_pskip_if_supported(0).unwrap());
        let pool = encoder.zero_copy_420v_pool().unwrap();
        let frame = Frame::from_apple_pixel_buffer(fill_nv12_solid(&pool, size, 128, 128, 128));
        encoder.write_frame(&frame).unwrap();
        encoder.flush_active_chunk().unwrap();
        let fell_back = !encoder.append_pskip_if_supported(1).unwrap();
        assert!(fell_back);
        encoder.write_frame(&frame).unwrap();
        let summary = encoder.finish().unwrap();
        assert_eq!(summary.frames, 2);
    }

    #[test]
    fn vt_pskip_synthesizes_decodable_baseline_duplicate_frames() {
        if !crate::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let size = FrameSize::new(64, 48);
        let output = dir.path().join("vt-pskip-baseline.mp4");
        let config = EncoderConfig::new(&output, size, Fps::new(30, 1), 3, Codec::H264);
        // SAFETY: kVTProfileLevel_H264_Baseline_AutoLevel is a live static CFString on macOS.
        let baseline = unsafe { objc2_video_toolbox::kVTProfileLevel_H264_Baseline_AutoLevel };
        let mut encoder = guarded("opening baseline passthrough encoder", || {
            VtPassthroughEncoder::open(config, 1, None, Some(baseline))
        })
        .unwrap();
        let pool = encoder.zero_copy_420v_pool().unwrap();
        let frame = Frame::from_apple_pixel_buffer(fill_nv12_solid(&pool, size, 90, 110, 150));
        encoder.write_frame(&frame).unwrap();
        encoder.flush_active_chunk().unwrap();
        assert!(encoder.append_pskip_if_supported(1).unwrap());
        assert!(encoder.append_pskip_if_supported(2).unwrap());
        let summary = encoder.finish().unwrap();
        assert_eq!(summary.frames, 3);
        let info = crate::probe(&output).unwrap();
        assert_eq!(info.codec, "h264");
        assert_eq!(info.frames, 3);
    }

    #[test]
    fn wait_gpu_serializes_concurrent_callers_and_replays_errors() {
        let pool = ApplePixelPool::new(FrameSize::new(16, 16)).unwrap();
        let buffer = Arc::new(pool.checkout().unwrap());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let calls_hook = Arc::clone(&calls);
        let finished_hook = Arc::clone(&finished);
        buffer.set_gpu_wait(move || {
            calls_hook.fetch_add(1, Ordering::SeqCst);
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
            finished_hook.store(true, Ordering::SeqCst);
            Ok(())
        });

        let b1 = Arc::clone(&buffer);
        let t1 = thread::spawn(move || b1.wait_gpu());
        entered_rx.recv().unwrap();

        let second_started = Arc::new(AtomicBool::new(false));
        let second_started_flag = Arc::clone(&second_started);
        let second_saw_finished = Arc::new(AtomicBool::new(false));
        let second_saw_finished_flag = Arc::clone(&second_saw_finished);
        let b2 = Arc::clone(&buffer);
        let finished_t2 = Arc::clone(&finished);
        let t2 = thread::spawn(move || {
            second_started_flag.store(true, Ordering::SeqCst);
            let res = b2.wait_gpu();
            second_saw_finished_flag.store(finished_t2.load(Ordering::SeqCst), Ordering::SeqCst);
            res
        });

        while !second_started.load(Ordering::SeqCst) {
            thread::yield_now();
        }
        thread::sleep(Duration::from_millis(20));
        assert!(!finished.load(Ordering::SeqCst));
        assert!(!t2.is_finished(), "second caller must block until GPU wait completes");

        release_tx.send(()).unwrap();
        assert_eq!(t1.join().unwrap(), Ok(()));
        assert_eq!(t2.join().unwrap(), Ok(()));
        assert!(second_saw_finished.load(Ordering::SeqCst));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let err_buf = Arc::new(pool.checkout().unwrap());
        let (err_entered_tx, err_entered_rx) = std::sync::mpsc::channel();
        let (err_release_tx, err_release_rx) = std::sync::mpsc::channel();
        let err_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let err_calls_hook = Arc::clone(&err_calls);
        err_buf.set_gpu_wait(move || {
            err_calls_hook.fetch_add(1, Ordering::SeqCst);
            let _ = err_entered_tx.send(());
            let _ = err_release_rx.recv();
            Err("gpu timeout".to_owned())
        });

        let e1 = Arc::clone(&err_buf);
        let et1 = thread::spawn(move || e1.wait_gpu());
        err_entered_rx.recv().unwrap();

        let e2 = Arc::clone(&err_buf);
        let et2 = thread::spawn(move || e2.wait_gpu());
        thread::sleep(Duration::from_millis(20));
        assert!(!et2.is_finished());

        err_release_tx.send(()).unwrap();
        assert_eq!(et1.join().unwrap().unwrap_err(), "gpu timeout");
        assert_eq!(et2.join().unwrap().unwrap_err(), "gpu timeout");
        assert_eq!(err_buf.wait_gpu().unwrap_err(), "gpu timeout");
        assert_eq!(err_calls.load(Ordering::SeqCst), 1);
    }
}
