use std::ptr::{self, NonNull};

use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVMediaTypeAudio};
use objc2_avf_audio::{
    AVEncoderBitRateKey, AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey, AVLinearPCMIsFloatKey,
    AVLinearPCMIsNonInterleaved, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_audio_types::{AudioStreamBasicDescription, kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMAudioSampleBufferCreateReadyWithPacketDescriptions, CMBlockBuffer,
    CMFormatDescription, CMSampleBuffer, CMTime, kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use super::{dictionary, number, writer_failure};
use crate::{EncoderConfig, MediaError, mix::Mixer};

const TIMESCALE: i32 = 48_000;
const CHANNELS: i32 = 2;
pub(super) const FRAME_BYTES: usize = CHANNELS as usize * size_of::<f32>();
const AAC_BIT_RATE: i32 = 192_000;
// why: CoreAudio's four-char codes for 'lpcm' and 'aac '.
const LINEAR_PCM: u32 = 0x6C70_636D;
const MPEG4_AAC: u32 = 0x6161_6320;

pub(super) struct AudioFeed {
    mixer: Box<Mixer>,
    input: Retained<AVAssetWriterInput>,
    format: CFRetained<CMFormatDescription>,
    pcm: Vec<f32>,
    pending: Option<CFRetained<CMSampleBuffer>>,
    done: bool,
    marked: bool,
}

pub(super) fn prepare(writer: &AVAssetWriter, config: &EncoderConfig) -> Result<Option<AudioFeed>, MediaError> {
    if config.audio.is_empty() {
        return Ok(None);
    }
    let mixer = Box::new(Mixer::open(&config.audio, config.duration_s(), config.loudness.as_ref())?);
    let media_type = constant!(AVMediaTypeAudio);
    let aac = aac_settings()?;
    // SAFETY: the settings are checked by canApply before the input is created, so the writer does not raise.
    if !unsafe { writer.canApplyOutputSettings_forMediaType(Some(&aac), media_type) } {
        return Err(MediaError::Native { message: "AVAssetWriter refuses the AAC audio settings".into() });
    }
    // SAFETY: the media type and the settings were just checked.
    let input = unsafe { AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(media_type, Some(&aac)) };
    // SAFETY: a live input; audio is appended as fast as it is mixed.
    unsafe { input.setExpectsMediaDataInRealTime(false) };
    // SAFETY: canAddInput is checked before addInput, and the writer has not started.
    if !unsafe { writer.canAddInput(&input) } {
        return Err(MediaError::Native { message: "AVAssetWriter does not accept the audio input".into() });
    }
    // SAFETY: canAddInput was checked above, and the writer has not started.
    unsafe { writer.addInput(&input) };
    let format = pcm_format()?;
    Ok(Some(AudioFeed { mixer, input, format, pcm: Vec::new(), pending: None, done: false, marked: false }))
}

impl AudioFeed {
    pub(super) fn feed(&mut self, writer: &AVAssetWriter) -> Result<bool, MediaError> {
        let mut progressed = false;
        while !self.done {
            if self.pending.is_none() {
                let first = self.mixer.emitted() as i64;
                if self.mixer.next_block(&mut self.pcm)? == 0 {
                    self.done = true;
                    self.finish_input(writer)?;
                } else {
                    self.pending = Some(pcm_sample(&self.format, &self.pcm, first)?);
                }
                continue;
            }
            // SAFETY: a read of the input's readiness.
            if !unsafe { self.input.isReadyForMoreMediaData() } {
                break;
            }
            // SAFETY: a read of the writer's state, before each append.
            if unsafe { writer.status() } != AVAssetWriterStatus::Writing {
                return Err(writer_failure(writer, "writing the audio"));
            }
            let Some(sample) = self.pending.take() else {
                break;
            };
            // SAFETY: the writer is writing and the input is ready; the input retains the sample.
            if !unsafe { self.input.appendSampleBuffer(&sample) } {
                return Err(writer_failure(writer, "appending an audio sample"));
            }
            progressed = true;
        }
        Ok(progressed)
    }

    fn finish_input(&mut self, writer: &AVAssetWriter) -> Result<(), MediaError> {
        if self.marked {
            return Ok(());
        }
        // SAFETY: a read of the writer's state.
        if unsafe { writer.status() } != AVAssetWriterStatus::Writing {
            return Err(writer_failure(writer, "finishing the audio input"));
        }
        self.marked = true;
        // SAFETY: the writer is writing (checked above), and the input is marked once.
        unsafe { self.input.markAsFinished() };
        Ok(())
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }
}

fn pcm_sample(format: &CMFormatDescription, pcm: &[f32], first: i64) -> Result<CFRetained<CMSampleBuffer>, MediaError> {
    let bytes = size_of_val(pcm);
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    // SAFETY: CoreMedia allocates a block of `bytes` now; the out pointer is a live local.
    let status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            bytes,
            None,
            ptr::null(),
            0,
            bytes,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        )
    };
    let block = NonNull::new(block)
        .filter(|_| status == 0)
        // SAFETY: a block created above with a +1 retain count, which CFRetained takes over.
        .map(|block| unsafe { CFRetained::from_raw(block) })
        .ok_or_else(|| MediaError::Native { message: format!("allocating an audio block failed ({status})") })?;
    // SAFETY: the block holds exactly `bytes`, and the source is the live slice.
    let status = unsafe { CMBlockBuffer::replace_data_bytes(NonNull::from(pcm).cast(), &block, 0, bytes) };
    if status != 0 {
        return Err(MediaError::Native { message: format!("filling an audio block failed ({status})") });
    }
    let mut sample: *mut CMSampleBuffer = ptr::null_mut();
    // SAFETY: the block and the format are live; linear PCM needs no packet descriptions.
    let status = unsafe {
        CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            None,
            &block,
            format,
            (pcm.len() / 2) as isize,
            frame_time(first),
            ptr::null(),
            NonNull::from(&mut sample),
        )
    };
    NonNull::new(sample)
        .filter(|_| status == 0)
        // SAFETY: a sample created above with a +1 retain count, which CFRetained takes over.
        .map(|sample| unsafe { CFRetained::from_raw(sample) })
        .ok_or_else(|| MediaError::Native { message: format!("creating an audio sample failed ({status})") })
}

fn pcm_format() -> Result<CFRetained<CMFormatDescription>, MediaError> {
    let description = AudioStreamBasicDescription {
        mSampleRate: f64::from(TIMESCALE),
        mFormatID: LINEAR_PCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: FRAME_BYTES as u32,
        mFramesPerPacket: 1,
        mBytesPerFrame: FRAME_BYTES as u32,
        mChannelsPerFrame: CHANNELS as u32,
        mBitsPerChannel: 32,
        mReserved: 0,
    };
    let mut format: *const CMFormatDescription = ptr::null();
    // SAFETY: the description is a live local; no layout, cookie or extensions are passed.
    let status = unsafe {
        CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(&description),
            0,
            ptr::null(),
            0,
            ptr::null(),
            None,
            NonNull::from(&mut format),
        )
    };
    NonNull::new(format.cast_mut())
        .filter(|_| status == 0)
        // SAFETY: a description created above with a +1 retain count, which CFRetained takes over.
        .map(|format| unsafe { CFRetained::from_raw(format) })
        .ok_or_else(|| MediaError::Native { message: format!("creating the audio format failed ({status})") })
}

pub(super) fn frames(seconds: f64) -> i64 {
    (seconds * f64::from(TIMESCALE)).round() as i64
}

// why: float keeps peaks above full scale for the limiter instead of clipping them in the reader.
pub(super) fn pcm_settings() -> Result<Retained<NSDictionary<NSString, AnyObject>>, MediaError> {
    Ok(dictionary(vec![
        (constant!(AVFormatIDKey), number(NSNumber::numberWithUnsignedInt(LINEAR_PCM))),
        (constant!(AVSampleRateKey), number(NSNumber::numberWithDouble(f64::from(TIMESCALE)))),
        (constant!(AVNumberOfChannelsKey), number(NSNumber::numberWithInt(CHANNELS))),
        (constant!(AVLinearPCMBitDepthKey), number(NSNumber::numberWithInt(32))),
        (constant!(AVLinearPCMIsFloatKey), number(NSNumber::numberWithBool(true))),
        (constant!(AVLinearPCMIsBigEndianKey), number(NSNumber::numberWithBool(false))),
        (constant!(AVLinearPCMIsNonInterleaved), number(NSNumber::numberWithBool(false))),
    ]))
}

fn aac_settings() -> Result<Retained<NSDictionary<NSString, AnyObject>>, MediaError> {
    Ok(dictionary(vec![
        (constant!(AVFormatIDKey), number(NSNumber::numberWithUnsignedInt(MPEG4_AAC))),
        (constant!(AVSampleRateKey), number(NSNumber::numberWithDouble(f64::from(TIMESCALE)))),
        (constant!(AVNumberOfChannelsKey), number(NSNumber::numberWithInt(CHANNELS))),
        (constant!(AVEncoderBitRateKey), number(NSNumber::numberWithInt(AAC_BIT_RATE))),
    ]))
}

fn frame_time(frames: i64) -> CMTime {
    // SAFETY: CMTimeMake only builds a value.
    unsafe { CMTime::new(frames, TIMESCALE) }
}

pub(super) fn seconds(time: CMTime) -> f64 {
    // SAFETY: CMTimeGetSeconds is a pure conversion.
    unsafe { time.seconds() }
}
