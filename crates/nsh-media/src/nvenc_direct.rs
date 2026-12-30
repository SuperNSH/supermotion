use std::{
    any::Any,
    collections::VecDeque,
    ffi::OsString,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

#[cfg(target_os = "linux")]
use std::{
    ffi::{CStr, c_char, c_void},
    io::Write,
    os::{
        fd::{AsRawFd, IntoRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{ChildStdin, Command, ExitStatus, Stdio},
    sync::OnceLock,
    thread::{self, JoinHandle},
};

use crate::{
    Backend, Codec, Container, EncoderConfig, Fps, FrameSize, Hardware, MediaError, PixelFormat, Preset, Tune,
};
#[cfg(target_os = "linux")]
use crate::{
    EncodeSummary, FfmpegProcess, Frame, FrameLayout, ffmpeg::read_stderr, ffmpeg_binary, ffmpeg_installed,
    util::stderr_tail,
};

const NVENCAPI_VERSION: u32 = 0x0100_000c;
#[cfg(target_os = "linux")]
const NVENC_MIN_SUPPORTED_VERSION: u32 = (12 << 4) | 1;

const NV_ENCODE_API_FUNCTION_LIST_VER: u32 = 0x7102_000c;
const NV_ENCODE_API_FUNCTION_LIST_SIZE: usize = 2552;

const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = 0x7101_000c;
const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_SIZE: usize = 1552;

const NV_ENC_PRESET_CONFIG_VER: u32 = 0xf104_000c;
const NV_ENC_PRESET_CONFIG_SIZE: usize = 5128;
const PRESET_CONFIG_PRESET_CFG_OFFSET: usize = 8;

const NV_ENC_CONFIG_VER: u32 = 0xf108_000c;
const NV_ENC_CONFIG_SIZE: usize = 3584;
const CFG_PROFILE_GUID_OFFSET: usize = 4;
const CFG_GOP_LENGTH_OFFSET: usize = 20;
const CFG_FRAME_INTERVAL_P_OFFSET: usize = 24;
const CFG_RC_PARAMS_OFFSET: usize = 40;
const CFG_ENCODE_CODEC_CONFIG_OFFSET: usize = 168;

const RC_RATE_CONTROL_MODE_OFFSET: usize = 4;
const RC_CONST_QP_INTER_P_OFFSET: usize = 8;
const RC_CONST_QP_INTER_B_OFFSET: usize = 12;
const RC_CONST_QP_INTRA_OFFSET: usize = 16;
const RC_AVERAGE_BIT_RATE_OFFSET: usize = 20;
const RC_MAX_BIT_RATE_OFFSET: usize = 24;
const RC_VBV_BUFFER_SIZE_OFFSET: usize = 28;
const RC_VBV_INITIAL_DELAY_OFFSET: usize = 32;
const RC_FLAGS_OFFSET: usize = 36;
const RC_TARGET_QUALITY_OFFSET: usize = 88;
const RC_TARGET_QUALITY_LSB_OFFSET: usize = 89;
const RC_LOOKAHEAD_DEPTH_OFFSET: usize = 90;
const RC_MULTI_PASS_OFFSET: usize = 100;

const RC_FLAG_ENABLE_AQ: u32 = 0x0000_0008;
const RC_FLAG_ENABLE_LOOKAHEAD: u32 = 0x0000_0020;
const RC_FLAG_ENABLE_TEMPORAL_AQ: u32 = 0x0000_0100;
const RC_FLAG_AQ_STRENGTH_SHIFT: u32 = 12;
const RC_FLAG_AQ_STRENGTH_MASK: u32 = 0x0000_f000;

const H264_FLAGS_OFFSET: usize = 0;
const H264_FLAG_REPEAT_SPS_PPS: u32 = 0x0000_1000;
const H264_IDR_PERIOD_OFFSET: usize = 8;
const H264_VUI_PARAMS_OFFSET: usize = 72;
const H264_USE_BFRAMES_AS_REF_OFFSET: usize = 200;

const HEVC_FLAGS_OFFSET: usize = 16;
const HEVC_FLAG_REPEAT_SPS_PPS: u32 = 0x0000_0080;
const HEVC_PIXEL_BIT_DEPTH_MASK: u32 = 0x7 << 11;
const HEVC_IDR_PERIOD_OFFSET: usize = 20;
const HEVC_VUI_PARAMS_OFFSET: usize = 64;
const HEVC_USE_BFRAMES_AS_REF_OFFSET: usize = 180;

const AV1_FLAGS_OFFSET: usize = 16;
const AV1_FLAG_REPEAT_SEQ_HDR: u32 = 0x0000_0020;
const AV1_INPUT_BIT_DEPTH_MASK: u32 = 0x7 << 12;
const AV1_PIXEL_BIT_DEPTH_MASK: u32 = 0x7 << 15;
const AV1_IDR_PERIOD_OFFSET: usize = 20;
const AV1_COLOR_PRIMARIES_OFFSET: usize = 68;
const AV1_TRANSFER_CHARACTERISTICS_OFFSET: usize = 72;
const AV1_MATRIX_COEFFICIENTS_OFFSET: usize = 76;

const VUI_VIDEO_SIGNAL_TYPE_PRESENT_OFFSET: usize = 8;
const VUI_VIDEO_FORMAT_OFFSET: usize = 12;
const VUI_VIDEO_FULL_RANGE_OFFSET: usize = 16;
const VUI_COLOUR_DESCRIPTION_PRESENT_OFFSET: usize = 20;
const VUI_COLOUR_PRIMARIES_OFFSET: usize = 24;
const VUI_TRANSFER_CHARACTERISTICS_OFFSET: usize = 28;
const VUI_COLOUR_MATRIX_OFFSET: usize = 32;
const VUI_VIDEO_FORMAT_UNSPECIFIED: u32 = 5;
const COLOR_BT709: u32 = 1;

const NV_ENC_INITIALIZE_PARAMS_VER: u32 = 0xf106_000c;
const NV_ENC_INITIALIZE_PARAMS_SIZE: usize = 1808;
const INIT_ENCODE_GUID_OFFSET: usize = 4;
const INIT_PRESET_GUID_OFFSET: usize = 20;
const INIT_ENCODE_WIDTH_OFFSET: usize = 36;
const INIT_ENCODE_HEIGHT_OFFSET: usize = 40;
const INIT_DAR_WIDTH_OFFSET: usize = 44;
const INIT_DAR_HEIGHT_OFFSET: usize = 48;
const INIT_FRAME_RATE_NUM_OFFSET: usize = 52;
const INIT_FRAME_RATE_DEN_OFFSET: usize = 56;
const INIT_ENABLE_ENCODE_ASYNC_OFFSET: usize = 60;
const INIT_ENABLE_PTD_OFFSET: usize = 64;
const INIT_ENCODE_CONFIG_PTR_OFFSET: usize = 88;
const INIT_MAX_ENCODE_WIDTH_OFFSET: usize = 96;
const INIT_MAX_ENCODE_HEIGHT_OFFSET: usize = 100;
const INIT_TUNING_INFO_OFFSET: usize = 136;
const INIT_BUFFER_FORMAT_OFFSET: usize = 140;

const NV_ENC_REGISTER_RESOURCE_VER: u32 = 0x7104_000c;
const NV_ENC_REGISTER_RESOURCE_SIZE: usize = 1536;
const REG_RESOURCE_TYPE_OFFSET: usize = 4;
const REG_WIDTH_OFFSET: usize = 8;
const REG_HEIGHT_OFFSET: usize = 12;
const REG_PITCH_OFFSET: usize = 16;
const REG_SUB_RESOURCE_INDEX_OFFSET: usize = 20;
const REG_RESOURCE_TO_REGISTER_OFFSET: usize = 24;
const REG_REGISTERED_RESOURCE_OFFSET: usize = 32;
const REG_BUFFER_FORMAT_OFFSET: usize = 40;
const REG_BUFFER_USAGE_OFFSET: usize = 44;

const NV_ENC_MAP_INPUT_RESOURCE_VER: u32 = 0x7104_000c;
const NV_ENC_MAP_INPUT_RESOURCE_SIZE: usize = 1544;
const MAP_REGISTERED_RESOURCE_OFFSET: usize = 16;
const MAP_MAPPED_RESOURCE_OFFSET: usize = 24;
const MAP_MAPPED_BUFFER_FMT_OFFSET: usize = 32;

const NV_ENC_CREATE_BITSTREAM_BUFFER_VER: u32 = 0x7101_000c;
const NV_ENC_CREATE_BITSTREAM_BUFFER_SIZE: usize = 776;
const BS_BITSTREAM_BUFFER_OFFSET: usize = 16;

const NV_ENC_PIC_PARAMS_VER: u32 = 0xf106_000c;
const NV_ENC_PIC_PARAMS_SIZE: usize = 3360;
const PIC_INPUT_WIDTH_OFFSET: usize = 4;
const PIC_INPUT_HEIGHT_OFFSET: usize = 8;
const PIC_INPUT_PITCH_OFFSET: usize = 12;
const PIC_ENCODE_PIC_FLAGS_OFFSET: usize = 16;
const PIC_FRAME_IDX_OFFSET: usize = 20;
const PIC_INPUT_TIMESTAMP_OFFSET: usize = 24;
const PIC_INPUT_DURATION_OFFSET: usize = 32;
const PIC_INPUT_BUFFER_OFFSET: usize = 40;
const PIC_OUTPUT_BITSTREAM_OFFSET: usize = 48;
const PIC_BUFFER_FMT_OFFSET: usize = 64;
const PIC_PICTURE_STRUCT_OFFSET: usize = 68;
const PIC_PICTURE_TYPE_OFFSET: usize = 72;

const NV_ENC_LOCK_BITSTREAM_VER: u32 = 0xf101_000c;
const NV_ENC_LOCK_BITSTREAM_SIZE: usize = 1552;
const LOCK_OUTPUT_BITSTREAM_OFFSET: usize = 8;
const LOCK_BITSTREAM_SIZE_OFFSET: usize = 36;
const LOCK_OUTPUT_TIMESTAMP_OFFSET: usize = 40;
const LOCK_BITSTREAM_PTR_OFFSET: usize = 56;
#[cfg(test)]
const LOCK_PICTURE_TYPE_OFFSET: usize = 64;

const OPEN_DEVICE_TYPE_OFFSET: usize = 4;
const OPEN_DEVICE_PTR_OFFSET: usize = 8;
const OPEN_API_VERSION_OFFSET: usize = 24;

const FN_IDX_INIT_ENC: usize = 12;
const FN_IDX_CREATE_BS: usize = 15;
const FN_IDX_DESTROY_BS: usize = 16;
const FN_IDX_ENC_PIC: usize = 17;
const FN_IDX_LOCK_BS: usize = 18;
const FN_IDX_UNLOCK_BS: usize = 19;
const FN_IDX_MAP_IN: usize = 26;
const FN_IDX_UNMAP_IN: usize = 27;
const FN_IDX_DESTROY_ENC: usize = 28;
const FN_IDX_OPEN_SESSION_EX: usize = 30;
const FN_IDX_REG_RES: usize = 31;
const FN_IDX_UNREG_RES: usize = 32;
const FN_IDX_GET_LAST_ERR: usize = 38;
const FN_IDX_GET_PRESET_CONFIG_EX: usize = 40;

const NV_ENC_DEVICE_TYPE_CUDA: u32 = 1;
const NV_ENC_INPUT_RESOURCE_TYPE_CUDADEVICEPTR: u32 = 1;
const NV_ENC_BUFFER_FORMAT_NV12: u32 = 0x1;
const NV_ENC_INPUT_IMAGE: u32 = 0;
const NV_ENC_PARAMS_RC_CONSTQP: u32 = 0;
const NV_ENC_PARAMS_RC_VBR: u32 = 1;
const NV_ENC_TWO_PASS_FULL_RESOLUTION: u32 = 2;
const NV_ENC_BFRAME_REF_MODE_MIDDLE: u32 = 2;
const NV_ENC_PIC_STRUCT_FRAME: u32 = 1;
const NV_ENC_PIC_FLAG_EOS: u32 = 8;
const NV_ENC_TUNING_INFO_HIGH_QUALITY: u32 = 1;
const NV_ENC_TUNING_INFO_LOW_LATENCY: u32 = 2;
const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
const NV_ENC_TUNING_INFO_LOSSLESS: u32 = 4;
#[cfg(target_os = "linux")]
const NV_ENC_SUCCESS: u32 = 0;
#[cfg(target_os = "linux")]
const NV_ENC_ERR_NEED_MORE_INPUT: u32 = 17;

#[cfg(target_os = "linux")]
const CUDA_SUCCESS: i32 = 0;
const CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD: u32 = 1;

const DEFAULT_GOP_LENGTH: u32 = 250;
const HQ_AQ_STRENGTH: u32 = 8;
const PITCH_ALIGNMENT: u32 = 256;
const MAX_POOL_VRAM_BYTES: u64 = 512 << 20;
const NVENC_H264_CQ_OFFSET: u8 = 6;
const NVENC_HEVC_CQ_OFFSET: u8 = 6;

const TS_PACKET_SIZE: usize = 188;
const TS_SYNC_BYTE: u8 = 0x47;
const TS_PAT_PID: u16 = 0x0000;
const TS_PMT_PID: u16 = 0x1000;
const TS_VIDEO_PID: u16 = 0x0100;
const TS_STREAM_TYPE_H264: u8 = 0x1b;
const TS_STREAM_TYPE_HEVC: u8 = 0x24;
const TS_CLOCK_HZ: u128 = 90_000;
const TS_BASE_TICKS: u64 = 90_000;

const NV_ENC_CODEC_H264_GUID: Guid =
    Guid::from_bytes([0x62, 0x27, 0xc8, 0x6b, 0x63, 0x4e, 0xa4, 0x4c, 0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf]);
const NV_ENC_CODEC_HEVC_GUID: Guid =
    Guid::from_bytes([0x88, 0xdc, 0x0c, 0x79, 0x22, 0x45, 0x7b, 0x4d, 0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03]);
const NV_ENC_CODEC_AV1_GUID: Guid =
    Guid::from_bytes([0x89, 0x22, 0x35, 0x0a, 0xa7, 0x0a, 0x59, 0x47, 0x86, 0x2d, 0x5d, 0x15, 0xcd, 0x16, 0xd2, 0x54]);

const NV_ENC_PRESET_P1_GUID: Guid =
    Guid::from_bytes([0x3e, 0x8d, 0x0a, 0xfc, 0xf8, 0x45, 0xf8, 0x4c, 0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf]);
const NV_ENC_PRESET_P2_GUID: Guid =
    Guid::from_bytes([0xb8, 0xcf, 0x81, 0xf5, 0xd6, 0x88, 0x81, 0x43, 0x93, 0xf0, 0xdf, 0x13, 0xf9, 0xc2, 0x7d, 0xab]);
const NV_ENC_PRESET_P3_GUID: Guid =
    Guid::from_bytes([0x10, 0x01, 0x85, 0x36, 0x07, 0x3a, 0x1f, 0x44, 0x94, 0xd5, 0x36, 0x70, 0x63, 0x1f, 0x91, 0xf6]);
const NV_ENC_PRESET_P4_GUID: Guid =
    Guid::from_bytes([0x26, 0xb8, 0xa7, 0x90, 0x06, 0xdf, 0x62, 0x48, 0xb9, 0xd2, 0xcd, 0x6d, 0x73, 0xa0, 0x86, 0x81]);
const NV_ENC_PRESET_P5_GUID: Guid =
    Guid::from_bytes([0xb4, 0xe6, 0xc6, 0x21, 0x7a, 0x29, 0xba, 0x4c, 0x99, 0x8f, 0xb6, 0xcb, 0xde, 0x72, 0xad, 0xe3]);
const NV_ENC_PRESET_P6_GUID: Guid =
    Guid::from_bytes([0x79, 0xc2, 0x75, 0x8e, 0x99, 0x62, 0xb6, 0x4a, 0x83, 0x02, 0x0b, 0x21, 0x5a, 0x33, 0x5c, 0xf5]);
const NV_ENC_PRESET_P7_GUID: Guid =
    Guid::from_bytes([0x12, 0x8c, 0x84, 0x84, 0x71, 0x6f, 0x13, 0x4c, 0x93, 0x1b, 0x53, 0xe2, 0x83, 0xf5, 0x79, 0x74]);

const NV_ENC_H264_PROFILE_HIGH_GUID: Guid =
    Guid::from_bytes([0x09, 0xc3, 0xcb, 0xe7, 0x7a, 0x4f, 0x89, 0x4b, 0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10]);
const NV_ENC_HEVC_PROFILE_MAIN_GUID: Guid =
    Guid::from_bytes([0x9a, 0xc3, 0x14, 0xb5, 0x5b, 0xb5, 0xfa, 0x40, 0x87, 0x8f, 0xf1, 0x25, 0x3b, 0x4d, 0xfd, 0xec]);
const NV_ENC_AV1_PROFILE_MAIN_GUID: Guid =
    Guid::from_bytes([0xf5, 0x39, 0x2a, 0x5f, 0x4e, 0xf1, 0x95, 0x4f, 0x9a, 0x9e, 0xb7, 0x6d, 0x56, 0x8f, 0xcf, 0x97]);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self {
            data1: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            data2: u16::from_le_bytes([bytes[4], bytes[5]]),
            data3: u16::from_le_bytes([bytes[6], bytes[7]]),
            data4: [bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]],
        }
    }

    const fn to_bytes(self) -> [u8; 16] {
        let d1 = self.data1.to_le_bytes();
        let d2 = self.data2.to_le_bytes();
        let d3 = self.data3.to_le_bytes();
        [
            d1[0],
            d1[1],
            d1[2],
            d1[3],
            d2[0],
            d2[1],
            d3[0],
            d3[1],
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7],
        ]
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CudaExternalMemoryHandleDesc {
    handle_type: u32,
    _pad0: u32,
    fd: i32,
    _handle_pad: [u32; 3],
    size: u64,
    flags: u32,
    reserved: [u32; 16],
    _pad1: u32,
}

impl CudaExternalMemoryHandleDesc {
    fn opaque_fd(fd: i32, size: u64) -> Self {
        Self {
            handle_type: CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD,
            _pad0: 0,
            fd,
            _handle_pad: [0; 3],
            size,
            flags: 0,
            reserved: [0; 16],
            _pad1: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CudaExternalMemoryBufferDesc {
    offset: u64,
    size: u64,
    flags: u32,
    reserved: [u32; 16],
    _pad: u32,
}

impl CudaExternalMemoryBufferDesc {
    fn whole(size: u64) -> Self {
        Self { offset: 0, size, flags: 0, reserved: [0; 16], _pad: 0 }
    }
}

#[repr(C)]
#[derive(Clone)]
struct RawStruct<const WORDS: usize> {
    words: [u64; WORDS],
}

impl<const WORDS: usize> RawStruct<WORDS> {
    fn new_versioned(version: u32) -> Self {
        let mut s = Self { words: [0; WORDS] };
        s.write_u32(0, version);
        s
    }

    fn as_bytes(&self) -> &[u8] {
        // SAFETY: `words` is a contiguous `[u64; WORDS]` initialized to zero or written bytes; viewing as `&[u8]` is always valid.
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), WORDS * 8) }
    }

    fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `words` is uniquely borrowed `[u64; WORDS]`; viewing as `&mut [u8]` preserves alignment and initialization invariants.
        unsafe { std::slice::from_raw_parts_mut(self.words.as_mut_ptr().cast::<u8>(), WORDS * 8) }
    }

    #[cfg(target_os = "linux")]
    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.words.as_mut_ptr().cast()
    }

    fn write_u8(&mut self, offset: usize, value: u8) {
        self.as_bytes_mut()[offset] = value;
    }

    fn write_u16(&mut self, offset: usize, value: u16) {
        self.as_bytes_mut()[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        self.as_bytes_mut()[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn write_u64(&mut self, offset: usize, value: u64) {
        self.as_bytes_mut()[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn write_ptr(&mut self, offset: usize, ptr: *mut std::ffi::c_void) {
        self.write_u64(offset, ptr as usize as u64);
    }

    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        self.as_bytes_mut()[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    #[cfg(test)]
    fn read_u8(&self, offset: usize) -> u8 {
        self.as_bytes()[offset]
    }

    #[cfg(test)]
    fn read_u16(&self, offset: usize) -> u16 {
        let slice = &self.as_bytes()[offset..offset + 2];
        u16::from_le_bytes([slice[0], slice[1]])
    }

    fn read_u32(&self, offset: usize) -> u32 {
        let slice = &self.as_bytes()[offset..offset + 4];
        u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
    }

    fn read_u64(&self, offset: usize) -> u64 {
        let slice = &self.as_bytes()[offset..offset + 8];
        u64::from_le_bytes([slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7]])
    }

    fn read_ptr(&self, offset: usize) -> *mut std::ffi::c_void {
        self.read_u64(offset) as usize as *mut std::ffi::c_void
    }
}

type FnListBuf = RawStruct<{ NV_ENCODE_API_FUNCTION_LIST_SIZE / 8 }>;
type OpenSessionBuf = RawStruct<{ NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_SIZE / 8 }>;
type PresetConfigBuf = RawStruct<{ NV_ENC_PRESET_CONFIG_SIZE / 8 }>;
type EncodeConfigBuf = RawStruct<{ NV_ENC_CONFIG_SIZE / 8 }>;
type InitParamsBuf = RawStruct<{ NV_ENC_INITIALIZE_PARAMS_SIZE / 8 }>;
type RegisterResourceBuf = RawStruct<{ NV_ENC_REGISTER_RESOURCE_SIZE / 8 }>;
type MapInputResourceBuf = RawStruct<{ NV_ENC_MAP_INPUT_RESOURCE_SIZE / 8 }>;
type CreateBitstreamBuf = RawStruct<{ NV_ENC_CREATE_BITSTREAM_BUFFER_SIZE / 8 }>;
type PicParamsBuf = RawStruct<{ NV_ENC_PIC_PARAMS_SIZE / 8 }>;
type LockBitstreamBuf = RawStruct<{ NV_ENC_LOCK_BITSTREAM_SIZE / 8 }>;

pub fn nvenc_pitch(width: u32) -> u32 {
    width.next_multiple_of(PITCH_ALIGNMENT)
}

fn nv12_pitched_bytes(pitch: u32, height: u32) -> usize {
    pitch as usize * height as usize * 3 / 2
}

fn default_crf_for(codec: Codec) -> u8 {
    match codec {
        Codec::Av1 => 32,
        _ => 18,
    }
}

fn nvenc_cq(codec: Codec, crf: Option<u8>) -> u8 {
    let base = crf.unwrap_or_else(|| default_crf_for(codec));
    match codec {
        Codec::H264 => base.saturating_add(NVENC_H264_CQ_OFFSET).clamp(1, 51),
        Codec::Hevc => base.saturating_add(NVENC_HEVC_CQ_OFFSET).clamp(1, 51),
        Codec::Av1 => {
            if base <= 18 {
                (u16::from(base) * 29 / 18).max(1) as u8
            } else {
                (29 + u16::from(base - 18) * 22 / 45).min(51) as u8
            }
        }
        _ => base.clamp(1, 51),
    }
}

fn is_hq_mode(config: &EncoderConfig) -> bool {
    let lossless = config.bitrate.is_none() && config.crf == Some(0);
    let zero_latency = config.tune == Some(Tune::ZeroLatency);
    let draft = config.draft && config.preset.is_none();
    !(zero_latency || lossless || draft)
}

fn lookahead_depth(config: &EncoderConfig, hq: bool) -> u16 {
    if !hq || config.gop == Some(1) {
        return 0;
    }
    let gop_cap = config.gop.map_or(32, |gop| gop.min(32));
    config.frames.saturating_sub(1).min(u64::from(gop_cap)) as u16
}

fn bframe_count(config: &EncoderConfig, hq: bool) -> usize {
    if !hq {
        return 0;
    }
    match config.gop {
        Some(gop) if gop <= 1 => 0,
        Some(gop) => (gop - 1).min(4) as usize,
        None => 4,
    }
}

fn pool_slot_count(config: &EncoderConfig) -> usize {
    let hq = is_hq_mode(config);
    let lookahead = usize::from(lookahead_depth(config, hq));
    let bframes = bframe_count(config, hq);
    let max_in_flight = lookahead + bframes + 4;
    let target = (max_in_flight + 56).clamp(16, 96);
    let pitch = nvenc_pitch(config.size.width);
    let slot_bytes = (u64::from(pitch) * u64::from(config.size.height) * 3 / 2).max(1);
    let vram_cap = (MAX_POOL_VRAM_BYTES / slot_bytes) as usize;
    target.min(vram_cap.max(max_in_flight + 16))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Default)]
struct SyncDrainTracker {
    has_output: bool,
    pending_since_output: usize,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl SyncDrainTracker {
    fn on_need_more_input(&mut self) {
        self.pending_since_output += 1;
    }

    fn on_success(&mut self) -> usize {
        // why: in synchronous NVENC mode, the first NV_ENC_SUCCESS releases 1 frame after initial lookahead delay and each subsequent NV_ENC_SUCCESS completes the full mini-GOP buffered since the previous output.
        let ready = if self.has_output {
            self.pending_since_output + 1
        } else {
            self.has_output = true;
            1
        };
        self.pending_since_output = 0;
        ready
    }
}

fn preset_guid_for(config: &EncoderConfig) -> Guid {
    match config.preset {
        Some(Preset::UltraFast) => NV_ENC_PRESET_P1_GUID,
        Some(Preset::SuperFast) => NV_ENC_PRESET_P2_GUID,
        Some(Preset::VeryFast | Preset::Faster) => NV_ENC_PRESET_P3_GUID,
        Some(Preset::Fast) => NV_ENC_PRESET_P4_GUID,
        Some(Preset::Medium) => NV_ENC_PRESET_P5_GUID,
        Some(Preset::Slow) => NV_ENC_PRESET_P6_GUID,
        Some(Preset::Slower | Preset::VerySlow) => NV_ENC_PRESET_P7_GUID,
        None if config.draft => NV_ENC_PRESET_P1_GUID,
        None => NV_ENC_PRESET_P7_GUID,
    }
}

fn tuning_info_for(config: &EncoderConfig) -> u32 {
    if config.tune == Some(Tune::ZeroLatency) {
        NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY
    } else if config.bitrate.is_none() && config.crf == Some(0) {
        NV_ENC_TUNING_INFO_LOSSLESS
    } else if config.draft && config.preset.is_none() {
        NV_ENC_TUNING_INFO_LOW_LATENCY
    } else {
        NV_ENC_TUNING_INFO_HIGH_QUALITY
    }
}

fn codec_guid_for(codec: Codec) -> Result<Guid, MediaError> {
    match codec {
        Codec::H264 => Ok(NV_ENC_CODEC_H264_GUID),
        Codec::Hevc => Ok(NV_ENC_CODEC_HEVC_GUID),
        Codec::Av1 => Ok(NV_ENC_CODEC_AV1_GUID),
        other => Err(MediaError::invalid_config(format!("direct NVENC does not support {other}"))),
    }
}

fn profile_guid_for(codec: Codec) -> Result<Guid, MediaError> {
    match codec {
        Codec::H264 => Ok(NV_ENC_H264_PROFILE_HIGH_GUID),
        Codec::Hevc => Ok(NV_ENC_HEVC_PROFILE_MAIN_GUID),
        Codec::Av1 => Ok(NV_ENC_AV1_PROFILE_MAIN_GUID),
        other => Err(MediaError::invalid_config(format!("direct NVENC does not support {other}"))),
    }
}

fn nvenc_size_limits(codec: Codec) -> ((u32, u32), (u32, u32)) {
    match codec {
        Codec::H264 => ((145, 49), (4096, 4096)),
        Codec::Hevc => ((129, 129), (8192, 8192)),
        Codec::Av1 => ((128, 128), (8192, 8192)),
        _ => ((0, 0), (0, 0)),
    }
}

pub fn nvenc_direct_supports_config(config: &EncoderConfig) -> bool {
    if config.hardware == Hardware::Auto && config.bitrate.is_none() && config.crf == Some(0) {
        return false;
    }
    validate_nvenc_direct_config(config).is_ok()
}

fn validate_nvenc_direct_config(config: &EncoderConfig) -> Result<(), MediaError> {
    if config.backend == Backend::Native {
        return Err(MediaError::invalid_config("direct NVENC is not used with --encoder native"));
    }
    if matches!(config.hardware, Hardware::Software | Hardware::VideoToolbox) {
        return Err(MediaError::invalid_config("direct NVENC requires hardware auto or nvenc"));
    }
    if !matches!(config.codec, Codec::H264 | Codec::Hevc | Codec::Av1) {
        return Err(MediaError::invalid_config(format!("direct NVENC does not support {}", config.codec)));
    }
    if !config.audio.is_empty() || !config.subtitles.is_empty() {
        return Err(MediaError::invalid_config("direct NVENC only handles video-only streams"));
    }
    if config.resolved_pix_fmt() != PixelFormat::Yuv420p {
        return Err(MediaError::invalid_config(format!(
            "direct NVENC requires yuv420p (NV12), got {}",
            config.resolved_pix_fmt()
        )));
    }
    if config.tune.is_some_and(|tune| tune != Tune::ZeroLatency) {
        return Err(MediaError::invalid_config("direct NVENC only supports --tune zerolatency"));
    }
    if !(config.size.width.is_multiple_of(2) && config.size.height.is_multiple_of(2)) {
        return Err(MediaError::invalid_config(format!(
            "direct NVENC requires even width and height, got {}",
            config.size
        )));
    }
    let ((min_w, min_h), (max_w, max_h)) = nvenc_size_limits(config.codec);
    if config.size.width < min_w
        || config.size.height < min_h
        || config.size.width > max_w
        || config.size.height > max_h
    {
        return Err(MediaError::invalid_config(format!(
            "direct NVENC {} supports {min_w}x{min_h}..={max_w}x{max_h}, got {}",
            config.codec, config.size
        )));
    }
    if config.frames == 0 {
        return Err(MediaError::invalid_config("frame count must be non-zero"));
    }
    if config.fps.num() == 0 || config.fps.den() == 0 {
        return Err(MediaError::invalid_config(format!("fps must be positive, got {}", config.fps.as_arg())));
    }
    let container = config.container()?;
    let ok_container = match config.codec {
        Codec::H264 | Codec::Hevc => matches!(container, Container::Mp4 | Container::Mov | Container::Matroska),
        Codec::Av1 => matches!(container, Container::Mp4 | Container::WebM | Container::Matroska),
        _ => false,
    };
    if !ok_container {
        return Err(MediaError::invalid_config(format!(
            "direct NVENC cannot write {} into .{}",
            config.codec,
            container.extension()
        )));
    }
    Ok(())
}

fn build_open_session_params(cuda_ctx: *mut std::ffi::c_void) -> OpenSessionBuf {
    let mut params = OpenSessionBuf::new_versioned(NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER);
    params.write_u32(OPEN_DEVICE_TYPE_OFFSET, NV_ENC_DEVICE_TYPE_CUDA);
    params.write_ptr(OPEN_DEVICE_PTR_OFFSET, cuda_ctx);
    params.write_u32(OPEN_API_VERSION_OFFSET, NVENCAPI_VERSION);
    params
}

fn build_preset_config() -> PresetConfigBuf {
    let mut preset = PresetConfigBuf::new_versioned(NV_ENC_PRESET_CONFIG_VER);
    preset.write_u32(PRESET_CONFIG_PRESET_CFG_OFFSET, NV_ENC_CONFIG_VER);
    preset
}

fn extract_encode_config(preset: &PresetConfigBuf) -> EncodeConfigBuf {
    let mut cfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
    let src = &preset.as_bytes()[PRESET_CONFIG_PRESET_CFG_OFFSET..PRESET_CONFIG_PRESET_CFG_OFFSET + NV_ENC_CONFIG_SIZE];
    cfg.write_bytes(0, src);
    cfg.write_u32(0, NV_ENC_CONFIG_VER);
    cfg
}

fn write_bt709_vui(cfg: &mut EncodeConfigBuf, vui_offset: usize) {
    cfg.write_u32(vui_offset + VUI_VIDEO_SIGNAL_TYPE_PRESENT_OFFSET, 1);
    cfg.write_u32(vui_offset + VUI_VIDEO_FORMAT_OFFSET, VUI_VIDEO_FORMAT_UNSPECIFIED);
    cfg.write_u32(vui_offset + VUI_VIDEO_FULL_RANGE_OFFSET, 0);
    cfg.write_u32(vui_offset + VUI_COLOUR_DESCRIPTION_PRESENT_OFFSET, 1);
    cfg.write_u32(vui_offset + VUI_COLOUR_PRIMARIES_OFFSET, COLOR_BT709);
    cfg.write_u32(vui_offset + VUI_TRANSFER_CHARACTERISTICS_OFFSET, COLOR_BT709);
    cfg.write_u32(vui_offset + VUI_COLOUR_MATRIX_OFFSET, COLOR_BT709);
}

fn apply_encode_config(
    cfg: &mut EncodeConfigBuf,
    config: &EncoderConfig,
    frame_interval_p: u32,
) -> Result<(), MediaError> {
    let profile = profile_guid_for(config.codec)?;
    let gop_length = config.gop.unwrap_or(DEFAULT_GOP_LENGTH);
    let hq = is_hq_mode(config);
    let lookahead = lookahead_depth(config, hq);

    cfg.write_u32(0, NV_ENC_CONFIG_VER);
    cfg.write_bytes(CFG_PROFILE_GUID_OFFSET, &profile.to_bytes());
    cfg.write_u32(CFG_GOP_LENGTH_OFFSET, gop_length);
    cfg.write_u32(CFG_FRAME_INTERVAL_P_OFFSET, frame_interval_p);

    let rc = CFG_RC_PARAMS_OFFSET;
    if let Some(bitrate) = config.bitrate {
        cfg.write_u32(rc + RC_RATE_CONTROL_MODE_OFFSET, NV_ENC_PARAMS_RC_VBR);
        cfg.write_u32(rc + RC_AVERAGE_BIT_RATE_OFFSET, bitrate.min(u64::from(u32::MAX)) as u32);
        cfg.write_u8(rc + RC_TARGET_QUALITY_OFFSET, 0);
        cfg.write_u8(rc + RC_TARGET_QUALITY_LSB_OFFSET, 0);
    } else if config.crf == Some(0) {
        cfg.write_u32(rc + RC_RATE_CONTROL_MODE_OFFSET, NV_ENC_PARAMS_RC_CONSTQP);
        cfg.write_u32(rc + RC_CONST_QP_INTER_P_OFFSET, 0);
        cfg.write_u32(rc + RC_CONST_QP_INTER_B_OFFSET, 0);
        cfg.write_u32(rc + RC_CONST_QP_INTRA_OFFSET, 0);
        cfg.write_u32(rc + RC_AVERAGE_BIT_RATE_OFFSET, 0);
        cfg.write_u8(rc + RC_TARGET_QUALITY_OFFSET, 0);
        cfg.write_u8(rc + RC_TARGET_QUALITY_LSB_OFFSET, 0);
    } else {
        let cq = nvenc_cq(config.codec, config.crf);
        cfg.write_u32(rc + RC_RATE_CONTROL_MODE_OFFSET, NV_ENC_PARAMS_RC_VBR);
        cfg.write_u32(rc + RC_AVERAGE_BIT_RATE_OFFSET, 0);
        cfg.write_u8(rc + RC_TARGET_QUALITY_OFFSET, cq);
        cfg.write_u8(rc + RC_TARGET_QUALITY_LSB_OFFSET, 0);
    }

    if let Some(max_rate) = config.max_rate {
        let max_u32 = max_rate.min(u64::from(u32::MAX)) as u32;
        let vbv = max_rate.saturating_mul(2).min(u64::from(u32::MAX)) as u32;
        cfg.write_u32(rc + RC_MAX_BIT_RATE_OFFSET, max_u32);
        cfg.write_u32(rc + RC_VBV_BUFFER_SIZE_OFFSET, vbv);
        cfg.write_u32(rc + RC_VBV_INITIAL_DELAY_OFFSET, 0);
    } else if let Some(bitrate) = config.bitrate {
        let bitrate_u32 = bitrate.min(u64::from(u32::MAX)) as u32;
        if cfg.read_u32(rc + RC_MAX_BIT_RATE_OFFSET) < bitrate_u32 {
            cfg.write_u32(rc + RC_MAX_BIT_RATE_OFFSET, bitrate_u32);
        }
    } else {
        cfg.write_u32(rc + RC_MAX_BIT_RATE_OFFSET, 0);
        cfg.write_u32(rc + RC_VBV_BUFFER_SIZE_OFFSET, 0);
        cfg.write_u32(rc + RC_VBV_INITIAL_DELAY_OFFSET, 0);
    }

    let mut rc_flags = cfg.read_u32(rc + RC_FLAGS_OFFSET);
    rc_flags &= !(RC_FLAG_ENABLE_AQ | RC_FLAG_ENABLE_LOOKAHEAD | RC_FLAG_ENABLE_TEMPORAL_AQ | RC_FLAG_AQ_STRENGTH_MASK);
    if hq {
        rc_flags |= RC_FLAG_ENABLE_AQ | ((HQ_AQ_STRENGTH & 0xf) << RC_FLAG_AQ_STRENGTH_SHIFT);
        if lookahead > 0 {
            rc_flags |= RC_FLAG_ENABLE_LOOKAHEAD;
        }
        cfg.write_u16(rc + RC_LOOKAHEAD_DEPTH_OFFSET, lookahead);
        cfg.write_u32(rc + RC_MULTI_PASS_OFFSET, NV_ENC_TWO_PASS_FULL_RESOLUTION);
    } else {
        cfg.write_u16(rc + RC_LOOKAHEAD_DEPTH_OFFSET, 0);
        cfg.write_u32(rc + RC_MULTI_PASS_OFFSET, 0);
    }
    cfg.write_u32(rc + RC_FLAGS_OFFSET, rc_flags);

    let cc = CFG_ENCODE_CODEC_CONFIG_OFFSET;
    let bframe_ref = if frame_interval_p >= 5 { NV_ENC_BFRAME_REF_MODE_MIDDLE } else { 0 };
    match config.codec {
        Codec::H264 => {
            let flags = cfg.read_u32(cc + H264_FLAGS_OFFSET) | H264_FLAG_REPEAT_SPS_PPS;
            cfg.write_u32(cc + H264_FLAGS_OFFSET, flags);
            cfg.write_u32(cc + H264_IDR_PERIOD_OFFSET, gop_length);
            cfg.write_u32(cc + H264_USE_BFRAMES_AS_REF_OFFSET, bframe_ref);
            write_bt709_vui(cfg, cc + H264_VUI_PARAMS_OFFSET);
        }
        Codec::Hevc => {
            let flags = (cfg.read_u32(cc + HEVC_FLAGS_OFFSET) & !HEVC_PIXEL_BIT_DEPTH_MASK) | HEVC_FLAG_REPEAT_SPS_PPS;
            cfg.write_u32(cc + HEVC_FLAGS_OFFSET, flags);
            cfg.write_u32(cc + HEVC_IDR_PERIOD_OFFSET, gop_length);
            cfg.write_u32(cc + HEVC_USE_BFRAMES_AS_REF_OFFSET, bframe_ref);
            write_bt709_vui(cfg, cc + HEVC_VUI_PARAMS_OFFSET);
        }
        Codec::Av1 => {
            let flags = (cfg.read_u32(cc + AV1_FLAGS_OFFSET) & !(AV1_INPUT_BIT_DEPTH_MASK | AV1_PIXEL_BIT_DEPTH_MASK))
                | AV1_FLAG_REPEAT_SEQ_HDR;
            cfg.write_u32(cc + AV1_FLAGS_OFFSET, flags);
            cfg.write_u32(cc + AV1_IDR_PERIOD_OFFSET, gop_length);
            cfg.write_u32(cc + AV1_COLOR_PRIMARIES_OFFSET, COLOR_BT709);
            cfg.write_u32(cc + AV1_TRANSFER_CHARACTERISTICS_OFFSET, COLOR_BT709);
            cfg.write_u32(cc + AV1_MATRIX_COEFFICIENTS_OFFSET, COLOR_BT709);
        }
        other => return Err(MediaError::invalid_config(format!("direct NVENC does not support {other}"))),
    }
    Ok(())
}

fn build_init_params(
    config: &EncoderConfig,
    encode_guid: Guid,
    preset_guid: Guid,
    tuning_info: u32,
    encode_cfg_ptr: *mut std::ffi::c_void,
) -> InitParamsBuf {
    let mut params = InitParamsBuf::new_versioned(NV_ENC_INITIALIZE_PARAMS_VER);
    params.write_bytes(INIT_ENCODE_GUID_OFFSET, &encode_guid.to_bytes());
    params.write_bytes(INIT_PRESET_GUID_OFFSET, &preset_guid.to_bytes());
    params.write_u32(INIT_ENCODE_WIDTH_OFFSET, config.size.width);
    params.write_u32(INIT_ENCODE_HEIGHT_OFFSET, config.size.height);
    params.write_u32(INIT_DAR_WIDTH_OFFSET, config.size.width);
    params.write_u32(INIT_DAR_HEIGHT_OFFSET, config.size.height);
    params.write_u32(INIT_FRAME_RATE_NUM_OFFSET, config.fps.num());
    params.write_u32(INIT_FRAME_RATE_DEN_OFFSET, config.fps.den());
    params.write_u32(INIT_ENABLE_ENCODE_ASYNC_OFFSET, 0);
    params.write_u32(INIT_ENABLE_PTD_OFFSET, 1);
    params.write_ptr(INIT_ENCODE_CONFIG_PTR_OFFSET, encode_cfg_ptr);
    params.write_u32(INIT_MAX_ENCODE_WIDTH_OFFSET, config.size.width);
    params.write_u32(INIT_MAX_ENCODE_HEIGHT_OFFSET, config.size.height);
    params.write_u32(INIT_TUNING_INFO_OFFSET, tuning_info);
    params.write_u32(INIT_BUFFER_FORMAT_OFFSET, NV_ENC_BUFFER_FORMAT_NV12);
    params
}

fn build_register_resource(size: FrameSize, pitch: u32, dev_ptr: u64) -> RegisterResourceBuf {
    let mut params = RegisterResourceBuf::new_versioned(NV_ENC_REGISTER_RESOURCE_VER);
    params.write_u32(REG_RESOURCE_TYPE_OFFSET, NV_ENC_INPUT_RESOURCE_TYPE_CUDADEVICEPTR);
    params.write_u32(REG_WIDTH_OFFSET, size.width);
    params.write_u32(REG_HEIGHT_OFFSET, size.height);
    params.write_u32(REG_PITCH_OFFSET, pitch);
    params.write_u32(REG_SUB_RESOURCE_INDEX_OFFSET, 0);
    params.write_ptr(REG_RESOURCE_TO_REGISTER_OFFSET, dev_ptr as usize as *mut std::ffi::c_void);
    params.write_u32(REG_BUFFER_FORMAT_OFFSET, NV_ENC_BUFFER_FORMAT_NV12);
    params.write_u32(REG_BUFFER_USAGE_OFFSET, NV_ENC_INPUT_IMAGE);
    params
}

fn build_map_input_resource(registered_resource: *mut std::ffi::c_void) -> MapInputResourceBuf {
    let mut params = MapInputResourceBuf::new_versioned(NV_ENC_MAP_INPUT_RESOURCE_VER);
    params.write_ptr(MAP_REGISTERED_RESOURCE_OFFSET, registered_resource);
    params
}

fn build_create_bitstream() -> CreateBitstreamBuf {
    CreateBitstreamBuf::new_versioned(NV_ENC_CREATE_BITSTREAM_BUFFER_VER)
}

fn build_pic_params(
    size: FrameSize,
    pitch: u32,
    frame_idx: u64,
    input_buffer: *mut std::ffi::c_void,
    output_bitstream: *mut std::ffi::c_void,
    buffer_fmt: u32,
) -> PicParamsBuf {
    let mut params = PicParamsBuf::new_versioned(NV_ENC_PIC_PARAMS_VER);
    params.write_u32(PIC_INPUT_WIDTH_OFFSET, size.width);
    params.write_u32(PIC_INPUT_HEIGHT_OFFSET, size.height);
    params.write_u32(PIC_INPUT_PITCH_OFFSET, pitch);
    params.write_u32(PIC_ENCODE_PIC_FLAGS_OFFSET, 0);
    params.write_u32(PIC_FRAME_IDX_OFFSET, frame_idx as u32);
    params.write_u64(PIC_INPUT_TIMESTAMP_OFFSET, frame_idx);
    params.write_u64(PIC_INPUT_DURATION_OFFSET, 1);
    params.write_ptr(PIC_INPUT_BUFFER_OFFSET, input_buffer);
    params.write_ptr(PIC_OUTPUT_BITSTREAM_OFFSET, output_bitstream);
    params.write_u32(PIC_BUFFER_FMT_OFFSET, buffer_fmt);
    params.write_u32(PIC_PICTURE_STRUCT_OFFSET, NV_ENC_PIC_STRUCT_FRAME);
    params.write_u32(PIC_PICTURE_TYPE_OFFSET, 0);
    params
}

fn build_eos_pic_params() -> PicParamsBuf {
    let mut params = PicParamsBuf::new_versioned(NV_ENC_PIC_PARAMS_VER);
    params.write_u32(PIC_ENCODE_PIC_FLAGS_OFFSET, NV_ENC_PIC_FLAG_EOS);
    params
}

fn build_lock_bitstream(output_bitstream: *mut std::ffi::c_void) -> LockBitstreamBuf {
    let mut params = LockBitstreamBuf::new_versioned(NV_ENC_LOCK_BITSTREAM_VER);
    params.write_ptr(LOCK_OUTPUT_BITSTREAM_OFFSET, output_bitstream);
    params
}

fn ivf_file_header(size: FrameSize, fps: Fps) -> [u8; 32] {
    let mut header = [0u8; 32];
    header[0..4].copy_from_slice(b"DKIF");
    header[4..6].copy_from_slice(&0u16.to_le_bytes());
    header[6..8].copy_from_slice(&32u16.to_le_bytes());
    header[8..12].copy_from_slice(b"AV01");
    header[12..14].copy_from_slice(&(size.width as u16).to_le_bytes());
    header[14..16].copy_from_slice(&(size.height as u16).to_le_bytes());
    header[16..20].copy_from_slice(&fps.num().to_le_bytes());
    header[20..24].copy_from_slice(&fps.den().to_le_bytes());
    header[24..28].copy_from_slice(&0u32.to_le_bytes());
    header[28..32].copy_from_slice(&0u32.to_le_bytes());
    header
}

fn ivf_frame_header(size_bytes: u32, pts: u64) -> [u8; 12] {
    let mut header = [0u8; 12];
    header[0..4].copy_from_slice(&size_bytes.to_le_bytes());
    header[4..12].copy_from_slice(&pts.to_le_bytes());
    header
}

fn mpeg2_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            if (crc & 0x8000_0000) != 0 {
                crc = (crc << 1) ^ 0x04c1_1db7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn frame_to_90khz(index: u64, fps: Fps) -> u64 {
    let num = u128::from(fps.num());
    let den = u128::from(fps.den());
    ((u128::from(index) * TS_CLOCK_HZ * den + num / 2) / num) as u64
}

fn encode_pes_timestamp(prefix: u8, ts: u64) -> [u8; 5] {
    let ts = ts & 0x1_ffff_ffff;
    [
        prefix | ((((ts >> 30) & 0x07) as u8) << 1) | 0x01,
        ((ts >> 22) & 0xff) as u8,
        ((((ts >> 15) & 0x7f) as u8) << 1) | 0x01,
        ((ts >> 7) & 0xff) as u8,
        (((ts & 0x7f) as u8) << 1) | 0x01,
    ]
}

fn build_psi_packet(pid: u16, cc: &mut u8, section_without_crc: &[u8]) -> [u8; TS_PACKET_SIZE] {
    let mut pkt = [0xffu8; TS_PACKET_SIZE];
    pkt[0] = TS_SYNC_BYTE;
    pkt[1] = 0x40 | ((pid >> 8) as u8 & 0x1f);
    pkt[2] = (pid & 0xff) as u8;
    pkt[3] = 0x10 | (*cc & 0x0f);
    *cc = (*cc + 1) & 0x0f;
    pkt[4] = 0x00;
    let end = 5 + section_without_crc.len();
    pkt[5..end].copy_from_slice(section_without_crc);
    let crc = mpeg2_crc32(section_without_crc);
    pkt[end..end + 4].copy_from_slice(&crc.to_be_bytes());
    pkt
}

struct MpegTsWriter {
    stream_type: u8,
    fps: Fps,
    reorder_delay: u64,
    emitted_packets: u64,
    pat_cc: u8,
    pmt_cc: u8,
    video_cc: u8,
    tables_written: bool,
    buf: Vec<u8>,
}

impl MpegTsWriter {
    fn new(codec: Codec, fps: Fps, reorder_delay: u64) -> Option<Self> {
        let stream_type = match codec {
            Codec::H264 => TS_STREAM_TYPE_H264,
            Codec::Hevc => TS_STREAM_TYPE_HEVC,
            _ => return None,
        };
        Some(Self {
            stream_type,
            fps,
            reorder_delay,
            emitted_packets: 0,
            pat_cc: 0,
            pmt_cc: 0,
            video_cc: 0,
            tables_written: false,
            buf: Vec::new(),
        })
    }

    fn packetize_frame(&mut self, payload: &[u8], output_ts: u64) -> &[u8] {
        const PAT_SECTION: [u8; 12] = [
            0x00,
            0xb0,
            0x0d,
            0x00,
            0x01,
            0xc1,
            0x00,
            0x00,
            0x00,
            0x01,
            0xe0 | ((TS_PMT_PID >> 8) as u8 & 0x1f),
            (TS_PMT_PID & 0xff) as u8,
        ];

        self.buf.clear();
        if !self.tables_written {
            self.buf.extend_from_slice(&build_psi_packet(TS_PAT_PID, &mut self.pat_cc, &PAT_SECTION));
            let pmt_section = [
                0x02,
                0xb0,
                0x12,
                0x00,
                0x01,
                0xc1,
                0x00,
                0x00,
                0xe0 | ((TS_VIDEO_PID >> 8) as u8 & 0x1f),
                (TS_VIDEO_PID & 0xff) as u8,
                0xf0,
                0x00,
                self.stream_type,
                0xe0 | ((TS_VIDEO_PID >> 8) as u8 & 0x1f),
                (TS_VIDEO_PID & 0xff) as u8,
                0xf0,
                0x00,
            ];
            self.buf.extend_from_slice(&build_psi_packet(TS_PMT_PID, &mut self.pmt_cc, &pmt_section));
            self.tables_written = true;
        }

        let dts = TS_BASE_TICKS + frame_to_90khz(self.emitted_packets, self.fps);
        let pts = (TS_BASE_TICKS + frame_to_90khz(output_ts.saturating_add(self.reorder_delay), self.fps)).max(dts);
        self.emitted_packets += 1;

        let mut pes_header = [0u8; 19];
        pes_header[0..9].copy_from_slice(&[0x00, 0x00, 0x01, 0xe0, 0x00, 0x00, 0x80, 0xc0, 0x0a]);
        pes_header[9..14].copy_from_slice(&encode_pes_timestamp(0x30, pts));
        pes_header[14..19].copy_from_slice(&encode_pes_timestamp(0x10, dts));

        let total_len = pes_header.len() + payload.len();
        let mut offset = 0usize;
        let mut first = true;
        while offset < total_len {
            let rem = total_len - offset;
            let cc = self.video_cc;
            self.video_cc = (self.video_cc + 1) & 0x0f;
            let mut pkt = [0xffu8; TS_PACKET_SIZE];
            pkt[0] = TS_SYNC_BYTE;
            pkt[1] = if first { 0x40 } else { 0x00 } | ((TS_VIDEO_PID >> 8) as u8 & 0x1f);
            pkt[2] = (TS_VIDEO_PID & 0xff) as u8;
            first = false;

            let (payload_start, take) = if rem >= 184 {
                pkt[3] = 0x10 | cc;
                (4, 184)
            } else {
                pkt[3] = 0x30 | cc;
                let af_len = (183 - rem) as u8;
                pkt[4] = af_len;
                if af_len >= 1 {
                    pkt[5] = 0x00;
                }
                (5 + usize::from(af_len), rem)
            };

            let mut dst_pos = payload_start;
            let mut left = take;
            if offset < pes_header.len() {
                let hdr_copy = (pes_header.len() - offset).min(left);
                pkt[dst_pos..dst_pos + hdr_copy].copy_from_slice(&pes_header[offset..offset + hdr_copy]);
                dst_pos += hdr_copy;
                offset += hdr_copy;
                left -= hdr_copy;
            }
            if left > 0 {
                let pay_off = offset - pes_header.len();
                pkt[dst_pos..dst_pos + left].copy_from_slice(&payload[pay_off..pay_off + left]);
                offset += left;
            }
            self.buf.extend_from_slice(&pkt);
        }
        &self.buf
    }
}

fn muxer_arguments(config: &EncoderConfig) -> Result<Vec<OsString>, MediaError> {
    let container = config.container()?;
    // why: piping raw Annex-B into ffmpeg drops B-frame ctts offsets and miscomputes duration, while MPEG-TS carries exact 90 kHz PTS and DTS without -r.
    let (raw_fmt, needs_input_fps) = match config.codec {
        Codec::H264 | Codec::Hevc => ("mpegts", false),
        Codec::Av1 => ("ivf", true),
        other => return Err(MediaError::invalid_config(format!("direct NVENC does not support {other}"))),
    };
    let mut args = Vec::with_capacity(20);
    for arg in ["-hide_banner", "-loglevel", "error", "-y", "-f", raw_fmt] {
        args.push(OsString::from(arg));
    }
    if needs_input_fps {
        args.push(OsString::from("-r"));
        args.push(OsString::from(config.fps.as_arg()));
    }
    for arg in ["-i", "pipe:0", "-an", "-c:v", "copy"] {
        args.push(OsString::from(arg));
    }
    if config.codec == Codec::Hevc {
        args.push(OsString::from("-tag:v"));
        args.push(OsString::from("hvc1"));
    }
    if config.faststart && matches!(container, Container::Mp4 | Container::Mov) {
        args.push(OsString::from("-movflags"));
        args.push(OsString::from("+faststart"));
    }
    args.push(config.output.as_os_str().to_owned());
    Ok(args)
}

fn pack_nv12_pitched(src: &[u8], size: FrameSize, pitch: u32, dst: &mut Vec<u8>) {
    let width = size.width as usize;
    let height = size.height as usize;
    let pitch = pitch as usize;
    let total_rows = height + height / 2;
    dst.resize(pitch * total_rows, 0);
    for row in 0..total_rows {
        let src_row = &src[row * width..(row + 1) * width];
        let dst_row = &mut dst[row * pitch..row * pitch + width];
        dst_row.copy_from_slice(src_row);
    }
}

fn pack_yuv420p_to_nv12_pitched(src: &[u8], size: FrameSize, pitch: u32, dst: &mut Vec<u8>) {
    let width = size.width as usize;
    let height = size.height as usize;
    let pitch = pitch as usize;
    let uv_width = width / 2;
    let uv_height = height / 2;
    let y_len = width * height;
    let u_len = uv_width * uv_height;
    dst.resize(pitch * (height + uv_height), 0);
    for row in 0..height {
        let src_row = &src[row * width..(row + 1) * width];
        dst[row * pitch..row * pitch + width].copy_from_slice(src_row);
    }
    let u_plane = &src[y_len..y_len + u_len];
    let v_plane = &src[y_len + u_len..y_len + u_len * 2];
    let uv_dst = &mut dst[height * pitch..];
    for row in 0..uv_height {
        let u_row = &u_plane[row * uv_width..(row + 1) * uv_width];
        let v_row = &v_plane[row * uv_width..(row + 1) * uv_width];
        let out_row = &mut uv_dst[row * pitch..row * pitch + width];
        for col in 0..uv_width {
            out_row[col * 2] = u_row[col];
            out_row[col * 2 + 1] = v_row[col];
        }
    }
}

fn unpack_nv12_pitched(src: &[u8], size: FrameSize, pitch: u32) -> Vec<u8> {
    let width = size.width as usize;
    let height = size.height as usize;
    let pitch = pitch as usize;
    let total_rows = height + height / 2;
    let mut dst = vec![0u8; width * total_rows];
    for row in 0..total_rows {
        let src_row = &src[row * pitch..row * pitch + width];
        dst[row * width..(row + 1) * width].copy_from_slice(src_row);
    }
    dst
}

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

type GpuWaitFn = Box<dyn FnOnce() -> Result<(), String> + Send>;

enum GpuWaitState {
    Ready,
    Pending(GpuWaitFn),
    Failed(String),
}

struct NvencPoolState {
    idle: VecDeque<usize>,
    aborted: bool,
    abort_reason: Option<String>,
}

struct PoolSlotMeta {
    owner: Arc<dyn Any + Send + Sync>,
    #[cfg(target_os = "linux")]
    dev_ptr: u64,
}

#[cfg(target_os = "linux")]
struct ReadbackCuda {
    cuda: &'static CudaApi,
    ctx: *mut c_void,
}

#[cfg(target_os = "linux")]
// SAFETY: `ReadbackCuda` is exclusively accessed behind a `Mutex` and pushes/pops its `CUcontext` on the calling thread via `CudaCtxGuard`.
unsafe impl Send for ReadbackCuda {}

struct NvencPoolInner {
    pool_id: u64,
    size: FrameSize,
    pitch: u32,
    slots: Vec<PoolSlotMeta>,
    state: Mutex<NvencPoolState>,
    available: Condvar,
    #[cfg(target_os = "linux")]
    readback: Mutex<Option<ReadbackCuda>>,
}

impl NvencPoolInner {
    fn lock_state(&self) -> MutexGuard<'_, NvencPoolState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn return_slot(&self, slot_id: usize) {
        let mut state = self.lock_state();
        state.idle.push_back(slot_id);
        self.available.notify_one();
    }

    fn abort(&self, reason: String) {
        let mut state = self.lock_state();
        if !state.aborted {
            state.aborted = true;
            state.abort_reason = Some(reason);
        }
        self.available.notify_all();
    }
}

struct NvencSlotLease {
    slot_id: usize,
    pool: Arc<NvencPoolInner>,
}

impl Drop for NvencSlotLease {
    fn drop(&mut self) {
        self.pool.return_slot(self.slot_id);
    }
}

#[derive(Clone)]
pub struct NvencPixelPool {
    inner: Arc<NvencPoolInner>,
}

impl NvencPixelPool {
    #[cfg(target_os = "linux")]
    fn new(size: FrameSize, pitch: u32, slots: Vec<PoolSlotMeta>, readback: ReadbackCuda) -> Self {
        let count = slots.len();
        Self {
            inner: Arc::new(NvencPoolInner {
                pool_id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
                size,
                pitch,
                slots,
                state: Mutex::new(NvencPoolState { idle: (0..count).collect(), aborted: false, abort_reason: None }),
                available: Condvar::new(),
                readback: Mutex::new(Some(readback)),
            }),
        }
    }

    #[cfg(test)]
    fn from_mock_owners(size: FrameSize, pitch: u32, owners: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        let count = owners.len();
        let slots = owners
            .into_iter()
            .map(|owner| PoolSlotMeta {
                owner,
                #[cfg(target_os = "linux")]
                dev_ptr: 0,
            })
            .collect();
        Self {
            inner: Arc::new(NvencPoolInner {
                pool_id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
                size,
                pitch,
                slots,
                state: Mutex::new(NvencPoolState { idle: (0..count).collect(), aborted: false, abort_reason: None }),
                available: Condvar::new(),
                #[cfg(target_os = "linux")]
                readback: Mutex::new(None),
            }),
        }
    }

    pub fn size(&self) -> FrameSize {
        self.inner.size
    }

    pub fn pitch(&self) -> u32 {
        self.inner.pitch
    }

    pub fn capacity(&self) -> usize {
        self.inner.slots.len()
    }

    pub fn abort(&self, reason: impl Into<String>) {
        self.inner.abort(reason.into());
    }

    pub fn checkout(&self) -> Result<NvencPixelBuffer, MediaError> {
        let mut state = self.inner.lock_state();
        loop {
            if state.aborted {
                let reason = state.abort_reason.clone().unwrap_or_else(|| "NVENC pixel pool aborted".to_owned());
                return Err(MediaError::writer(reason));
            }
            if let Some(slot_id) = state.idle.pop_front() {
                drop(state);
                return Ok(self.wrap_slot(slot_id));
            }
            state = self.inner.available.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    pub fn try_checkout(&self) -> Result<Option<NvencPixelBuffer>, MediaError> {
        let mut state = self.inner.lock_state();
        if state.aborted {
            let reason = state.abort_reason.clone().unwrap_or_else(|| "NVENC pixel pool aborted".to_owned());
            return Err(MediaError::writer(reason));
        }
        let slot_id = state.idle.pop_front();
        drop(state);
        Ok(slot_id.map(|id| self.wrap_slot(id)))
    }

    fn wrap_slot(&self, slot_id: usize) -> NvencPixelBuffer {
        let owner = self.inner.slots[slot_id].owner.clone();
        NvencPixelBuffer {
            pool_id: self.inner.pool_id,
            slot_id,
            size: self.inner.size,
            pitch: self.inner.pitch,
            owner,
            ready: AtomicBool::new(true),
            ready_wait: Mutex::new(GpuWaitState::Ready),
            lease: NvencSlotLease { slot_id, pool: self.inner.clone() },
        }
    }

    #[cfg(target_os = "linux")]
    fn pool_id(&self) -> u64 {
        self.inner.pool_id
    }

    #[cfg(target_os = "linux")]
    fn detach_readback(&self) {
        let mut guard = self.inner.readback.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }
}

pub struct NvencPixelBuffer {
    pool_id: u64,
    slot_id: usize,
    size: FrameSize,
    pitch: u32,
    owner: Arc<dyn Any + Send + Sync>,
    ready: AtomicBool,
    ready_wait: Mutex<GpuWaitState>,
    lease: NvencSlotLease,
}

impl NvencPixelBuffer {
    pub fn owner(&self) -> &Arc<dyn Any + Send + Sync> {
        &self.owner
    }

    pub fn pitch(&self) -> u32 {
        self.pitch
    }

    pub fn size(&self) -> FrameSize {
        self.size
    }

    pub fn set_gpu_wait(&self, wait: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let mut state = self.ready_wait.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = GpuWaitState::Pending(Box::new(wait));
        self.ready.store(false, Ordering::Release);
    }

    pub(crate) fn wait_gpu(&self) -> Result<(), String> {
        if self.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut state = self.ready_wait.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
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

    #[cfg(target_os = "linux")]
    pub(crate) fn nv12_bytes(&self) -> Result<Vec<u8>, MediaError> {
        self.wait_gpu().map_err(MediaError::native)?;
        let readback = self.lease.pool.readback.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(cuda_rb) = readback.as_ref() else {
            return Err(MediaError::native("NVENC pixel buffer cannot be read back after encoder teardown"));
        };
        let dev_ptr = self.lease.pool.slots[self.slot_id].dev_ptr;
        if dev_ptr == 0 {
            return Err(MediaError::native("NVENC pixel buffer has no device pointer"));
        }
        let _ctx_guard = CudaCtxGuard::push(cuda_rb.cuda, cuda_rb.ctx)?;
        let pitched_len = nv12_pitched_bytes(self.pitch, self.size.height);
        let mut pitched = vec![0u8; pitched_len];
        // SAFETY: `_ctx_guard` binds the owning CUDA context; `dev_ptr` is mapped for at least `pitched_len` bytes while `readback` lock is held.
        let res = unsafe { (cuda_rb.cuda.memcpy_dtoh)(pitched.as_mut_ptr().cast(), dev_ptr, pitched_len) };
        if res != CUDA_SUCCESS {
            return Err(MediaError::native(format!("cuMemcpyDtoH_v2 failed with CUDA error {res}")));
        }
        Ok(unpack_nv12_pitched(&pitched, self.size, self.pitch))
    }

    #[cfg(test)]
    fn slot_and_pool(&self) -> (usize, u64) {
        let _ = &self.lease;
        (self.slot_id, self.pool_id)
    }
}

#[cfg(target_os = "linux")]
pub struct ExternalMemorySlotSpec {
    pub fd: OwnedFd,
    pub allocation_size: u64,
    pub pitch: u32,
    pub owner: Arc<dyn Any + Send + Sync>,
}

#[cfg(target_os = "linux")]
type CuInitFn = unsafe extern "C" fn(u32) -> i32;
#[cfg(target_os = "linux")]
type CuDeviceGetCountFn = unsafe extern "C" fn(*mut i32) -> i32;
#[cfg(target_os = "linux")]
type CuDeviceGetFn = unsafe extern "C" fn(*mut i32, i32) -> i32;
#[cfg(target_os = "linux")]
type CuDeviceGetUuidFn = unsafe extern "C" fn(*mut [u8; 16], i32) -> i32;
#[cfg(target_os = "linux")]
type CuCtxCreateFn = unsafe extern "C" fn(*mut *mut c_void, u32, i32) -> i32;
#[cfg(target_os = "linux")]
type CuCtxDestroyFn = unsafe extern "C" fn(*mut c_void) -> i32;
#[cfg(target_os = "linux")]
type CuCtxPushCurrentFn = unsafe extern "C" fn(*mut c_void) -> i32;
#[cfg(target_os = "linux")]
type CuCtxPopCurrentFn = unsafe extern "C" fn(*mut *mut c_void) -> i32;
#[cfg(target_os = "linux")]
type CuImportExternalMemoryFn = unsafe extern "C" fn(*mut *mut c_void, *const CudaExternalMemoryHandleDesc) -> i32;
#[cfg(target_os = "linux")]
type CuExternalMemoryGetMappedBufferFn =
    unsafe extern "C" fn(*mut u64, *mut c_void, *const CudaExternalMemoryBufferDesc) -> i32;
#[cfg(target_os = "linux")]
type CuDestroyExternalMemoryFn = unsafe extern "C" fn(*mut c_void) -> i32;
#[cfg(target_os = "linux")]
type CuMemAllocFn = unsafe extern "C" fn(*mut u64, usize) -> i32;
#[cfg(target_os = "linux")]
type CuMemFreeFn = unsafe extern "C" fn(u64) -> i32;
#[cfg(target_os = "linux")]
type CuMemcpyHtoDFn = unsafe extern "C" fn(u64, *const c_void, usize) -> i32;
#[cfg(target_os = "linux")]
type CuMemcpyDtoHFn = unsafe extern "C" fn(*mut c_void, u64, usize) -> i32;

#[cfg(target_os = "linux")]
struct CudaApi {
    init: CuInitFn,
    device_get_count: CuDeviceGetCountFn,
    device_get: CuDeviceGetFn,
    device_get_uuid: CuDeviceGetUuidFn,
    ctx_create: CuCtxCreateFn,
    ctx_destroy: CuCtxDestroyFn,
    ctx_push_current: CuCtxPushCurrentFn,
    ctx_pop_current: CuCtxPopCurrentFn,
    import_external_memory: CuImportExternalMemoryFn,
    external_memory_get_mapped_buffer: CuExternalMemoryGetMappedBufferFn,
    destroy_external_memory: CuDestroyExternalMemoryFn,
    mem_alloc: CuMemAllocFn,
    mem_free: CuMemFreeFn,
    memcpy_htod: CuMemcpyHtoDFn,
    memcpy_dtoh: CuMemcpyDtoHFn,
}

#[cfg(target_os = "linux")]
type NvEncodeApiGetMaxSupportedVersionFn = unsafe extern "C" fn(*mut u32) -> u32;
#[cfg(target_os = "linux")]
type NvEncodeApiCreateInstanceFn = unsafe extern "C" fn(*mut c_void) -> u32;

#[cfg(target_os = "linux")]
struct NvencLib {
    get_max_supported_version: NvEncodeApiGetMaxSupportedVersionFn,
    create_instance: NvEncodeApiCreateInstanceFn,
}

#[cfg(target_os = "linux")]
type NvEncInitEncFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncCreateBsFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncDestroyBsFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncEncodePicFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncLockBsFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncUnlockBsFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncMapInFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncUnmapInFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncDestroyEncFn = unsafe extern "C" fn(*mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncOpenSessionExFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncRegResFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncUnregResFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg(target_os = "linux")]
type NvEncGetLastErrFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
#[cfg(target_os = "linux")]
type NvEncGetPresetConfigExFn = unsafe extern "C" fn(*mut c_void, Guid, Guid, u32, *mut c_void) -> u32;

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct NvencFns {
    init_enc: NvEncInitEncFn,
    create_bs: NvEncCreateBsFn,
    destroy_bs: NvEncDestroyBsFn,
    enc_pic: NvEncEncodePicFn,
    lock_bs: NvEncLockBsFn,
    unlock_bs: NvEncUnlockBsFn,
    map_in: NvEncMapInFn,
    unmap_in: NvEncUnmapInFn,
    destroy_enc: NvEncDestroyEncFn,
    open_session_ex: NvEncOpenSessionExFn,
    reg_res: NvEncRegResFn,
    unreg_res: NvEncUnregResFn,
    get_last_err: Option<NvEncGetLastErrFn>,
    get_preset_config_ex: NvEncGetPresetConfigExFn,
}

#[cfg(target_os = "linux")]
fn dlerror_string() -> String {
    // SAFETY: `dlerror` returns either null or a valid NUL-terminated error string from the dynamic loader.
    let ptr = unsafe { libc::dlerror() };
    if ptr.is_null() {
        return "unknown dynamic loader error".to_owned();
    }
    // SAFETY: non-null pointer returned by `dlerror` points to a NUL-terminated C string.
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

#[cfg(target_os = "linux")]
fn dlopen_library(name: &CStr) -> Result<*mut c_void, String> {
    // why: libcuda and libnvidia-encode must stay mapped for process lifetime because unloading NVIDIA drivers crashes teardown.
    // SAFETY: `name` is a valid NUL-terminated shared object name.
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        return Err(format!("dlopen({}) failed: {}", name.to_string_lossy(), dlerror_string()));
    }
    Ok(handle)
}

#[cfg(target_os = "linux")]
fn load_symbol<T: Copy>(handle: *mut c_void, symbol: &CStr) -> Result<T, String> {
    // SAFETY: `handle` is an open shared library handle and `symbol` is a valid NUL-terminated name.
    let ptr = unsafe { libc::dlsym(handle, symbol.as_ptr()) };
    if ptr.is_null() {
        return Err(format!("dlsym({}) failed: {}", symbol.to_string_lossy(), dlerror_string()));
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    // SAFETY: `ptr` is a non-null symbol address matching the caller's extern "C" function pointer type `T`.
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

#[cfg(target_os = "linux")]
fn load_cuda_api() -> Result<&'static CudaApi, String> {
    static CUDA: OnceLock<Result<CudaApi, String>> = OnceLock::new();
    CUDA.get_or_init(|| {
        let lib = dlopen_library(c"libcuda.so.1")?;
        Ok(CudaApi {
            init: load_symbol(lib, c"cuInit")?,
            device_get_count: load_symbol(lib, c"cuDeviceGetCount")?,
            device_get: load_symbol(lib, c"cuDeviceGet")?,
            device_get_uuid: load_symbol(lib, c"cuDeviceGetUuid")?,
            ctx_create: load_symbol(lib, c"cuCtxCreate_v2")?,
            ctx_destroy: load_symbol(lib, c"cuCtxDestroy_v2")?,
            ctx_push_current: load_symbol(lib, c"cuCtxPushCurrent_v2")?,
            ctx_pop_current: load_symbol(lib, c"cuCtxPopCurrent_v2")?,
            import_external_memory: load_symbol(lib, c"cuImportExternalMemory")?,
            external_memory_get_mapped_buffer: load_symbol(lib, c"cuExternalMemoryGetMappedBuffer")?,
            destroy_external_memory: load_symbol(lib, c"cuDestroyExternalMemory")?,
            mem_alloc: load_symbol(lib, c"cuMemAlloc_v2")?,
            mem_free: load_symbol(lib, c"cuMemFree_v2")?,
            memcpy_htod: load_symbol(lib, c"cuMemcpyHtoD_v2")?,
            memcpy_dtoh: load_symbol(lib, c"cuMemcpyDtoH_v2")?,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

#[cfg(target_os = "linux")]
fn load_nvenc_lib() -> Result<&'static NvencLib, String> {
    static NVENC: OnceLock<Result<NvencLib, String>> = OnceLock::new();
    NVENC
        .get_or_init(|| {
            let lib = dlopen_library(c"libnvidia-encode.so.1")?;
            let get_max_supported_version: NvEncodeApiGetMaxSupportedVersionFn =
                load_symbol(lib, c"NvEncodeAPIGetMaxSupportedVersion")?;
            let create_instance: NvEncodeApiCreateInstanceFn = load_symbol(lib, c"NvEncodeAPICreateInstance")?;
            let mut max_ver = 0u32;
            // SAFETY: `max_ver` is a live stack u32 out-parameter.
            let status = unsafe { get_max_supported_version(&raw mut max_ver) };
            if status != NV_ENC_SUCCESS {
                return Err(format!("NvEncodeAPIGetMaxSupportedVersion failed with status {status}"));
            }
            if max_ver < NVENC_MIN_SUPPORTED_VERSION {
                return Err(format!(
                    "NVENC max supported API version {}.{} is below required 12.1",
                    max_ver >> 4,
                    max_ver & 0xf
                ));
            }
            Ok(NvencLib { get_max_supported_version, create_instance })
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[cfg(target_os = "linux")]
fn read_fn_slot<T: Copy>(table: &FnListBuf, idx: usize, name: &str) -> Result<T, MediaError> {
    let ptr = table.read_ptr(idx * 8);
    if ptr.is_null() {
        return Err(MediaError::native(format!("NVENC function list missing {name} at slot {idx}")));
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    // SAFETY: `ptr` was populated by `NvEncodeAPICreateInstance` at verified ABI slot `idx` with signature `T`.
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

#[cfg(target_os = "linux")]
fn create_nvenc_fns(lib: &NvencLib) -> Result<NvencFns, MediaError> {
    let mut table = FnListBuf::new_versioned(NV_ENCODE_API_FUNCTION_LIST_VER);
    // SAFETY: `table` is 8-byte aligned, zeroed, sized to `NV_ENCODE_API_FUNCTION_LIST`, and versioned.
    let status = unsafe { (lib.create_instance)(table.as_mut_ptr()) };
    if status != NV_ENC_SUCCESS {
        return Err(MediaError::native(format!("NvEncodeAPICreateInstance failed with status {status}")));
    }
    let last_err_ptr = table.read_ptr(FN_IDX_GET_LAST_ERR * 8);
    let get_last_err = if last_err_ptr.is_null() {
        None
    } else {
        // SAFETY: non-null slot 38 is `nvEncGetLastErrorString`.
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, NvEncGetLastErrFn>(&last_err_ptr) })
    };
    Ok(NvencFns {
        init_enc: read_fn_slot(&table, FN_IDX_INIT_ENC, "nvEncInitializeEncoder")?,
        create_bs: read_fn_slot(&table, FN_IDX_CREATE_BS, "nvEncCreateBitstreamBuffer")?,
        destroy_bs: read_fn_slot(&table, FN_IDX_DESTROY_BS, "nvEncDestroyBitstreamBuffer")?,
        enc_pic: read_fn_slot(&table, FN_IDX_ENC_PIC, "nvEncEncodePicture")?,
        lock_bs: read_fn_slot(&table, FN_IDX_LOCK_BS, "nvEncLockBitstream")?,
        unlock_bs: read_fn_slot(&table, FN_IDX_UNLOCK_BS, "nvEncUnlockBitstream")?,
        map_in: read_fn_slot(&table, FN_IDX_MAP_IN, "nvEncMapInputResource")?,
        unmap_in: read_fn_slot(&table, FN_IDX_UNMAP_IN, "nvEncUnmapInputResource")?,
        destroy_enc: read_fn_slot(&table, FN_IDX_DESTROY_ENC, "nvEncDestroyEncoder")?,
        open_session_ex: read_fn_slot(&table, FN_IDX_OPEN_SESSION_EX, "nvEncOpenEncodeSessionEx")?,
        reg_res: read_fn_slot(&table, FN_IDX_REG_RES, "nvEncRegisterResource")?,
        unreg_res: read_fn_slot(&table, FN_IDX_UNREG_RES, "nvEncUnregisterResource")?,
        get_last_err,
        get_preset_config_ex: read_fn_slot(&table, FN_IDX_GET_PRESET_CONFIG_EX, "nvEncGetEncodePresetConfigEx")?,
    })
}

#[cfg(any(target_os = "linux", test))]
type NvencProbeCache = Mutex<Vec<([u8; 16], Result<i32, String>)>>;

#[cfg(any(target_os = "linux", test))]
fn probe_cached_with(
    cache: &NvencProbeCache,
    vulkan_device_uuid: [u8; 16],
    probe: impl FnOnce([u8; 16]) -> Result<i32, String>,
) -> Result<i32, String> {
    let mut entries = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, cached)) = entries.iter().find(|(uuid, _)| *uuid == vulkan_device_uuid) {
        return cached.clone();
    }
    let result = probe(vulkan_device_uuid);
    entries.push((vulkan_device_uuid, result.clone()));
    result
}

#[cfg(target_os = "linux")]
struct ProbeCudaCtx {
    cuda: &'static CudaApi,
    ctx: *mut c_void,
}

#[cfg(target_os = "linux")]
impl Drop for ProbeCudaCtx {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            // SAFETY: `self.ctx` was created by `cuCtxCreate_v2` and popped from the thread stack before drop.
            let _ = unsafe { (self.cuda.ctx_destroy)(self.ctx) };
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_nvenc_session_support(cuda: &'static CudaApi, nvenc: &'static NvencLib, dev: i32) -> Result<(), String> {
    let fns = create_nvenc_fns(nvenc).map_err(|err| err.to_string())?;
    let mut cuda_ctx: *mut c_void = std::ptr::null_mut();
    // SAFETY: `cuInit` succeeded before this call and `dev` is a valid CUDA device handle.
    let ctx_res = unsafe { (cuda.ctx_create)(&raw mut cuda_ctx, 0, dev) };
    if ctx_res != CUDA_SUCCESS || cuda_ctx.is_null() {
        return Err(format!("cuCtxCreate_v2 failed during NVENC probe with CUDA error {ctx_res}"));
    }
    let mut popped: *mut c_void = std::ptr::null_mut();
    // SAFETY: pops the context that `cuCtxCreate_v2` pushed onto the current thread.
    let _ = unsafe { (cuda.ctx_pop_current)(&raw mut popped) };
    let owned_ctx = ProbeCudaCtx { cuda, ctx: cuda_ctx };

    let _guard = CudaCtxGuard::push(cuda, owned_ctx.ctx).map_err(|err| err.to_string())?;
    let mut open_params = build_open_session_params(owned_ctx.ctx);
    let mut encoder: *mut c_void = std::ptr::null_mut();
    // SAFETY: `open_params` is versioned with a live CUDA context; `encoder` is a valid out-parameter.
    let open_status = unsafe { (fns.open_session_ex)(open_params.as_mut_ptr(), &raw mut encoder) };
    if open_status != NV_ENC_SUCCESS || encoder.is_null() {
        return Err(format!("NVENC encode session unsupported on CUDA device {dev} (status {open_status})"));
    }
    // SAFETY: `encoder` was just opened by `nvEncOpenEncodeSessionEx` under the active CUDA context.
    let _ = unsafe { (fns.destroy_enc)(encoder) };
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn nvenc_direct_probe(vulkan_device_uuid: [u8; 16]) -> Result<i32, String> {
    // why: compute-only GPUs (A100/H100) ship libnvidia-encode without NVENC silicon and only reject on nvEncOpenEncodeSessionEx.
    static PROBE_CACHE: OnceLock<NvencProbeCache> = OnceLock::new();
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    probe_cached_with(cache, vulkan_device_uuid, |uuid_target| {
        let cuda = load_cuda_api()?;
        let nvenc = load_nvenc_lib()?;
        let mut max_ver = 0u32;
        // SAFETY: `max_ver` is a live stack u32 out-parameter.
        let ver_status = unsafe { (nvenc.get_max_supported_version)(&raw mut max_ver) };
        if ver_status != NV_ENC_SUCCESS || max_ver < NVENC_MIN_SUPPORTED_VERSION {
            return Err(format!("NVENC API version check failed (status {ver_status}, version {max_ver:#x})"));
        }
        // SAFETY: `cuInit(0)` is safe to invoke on any thread and idempotent in the CUDA driver.
        let init_res = unsafe { (cuda.init)(0) };
        if init_res != CUDA_SUCCESS {
            return Err(format!("cuInit failed with CUDA error {init_res}"));
        }
        let mut count = 0i32;
        // SAFETY: `count` is a live stack i32 out-parameter.
        let count_res = unsafe { (cuda.device_get_count)(&raw mut count) };
        if count_res != CUDA_SUCCESS {
            return Err(format!("cuDeviceGetCount failed with CUDA error {count_res}"));
        }
        if count <= 0 {
            return Err("no CUDA devices available".to_owned());
        }
        for ordinal in 0..count {
            let mut dev = 0i32;
            // SAFETY: `dev` is a live stack i32 out-parameter and `ordinal < count`.
            if unsafe { (cuda.device_get)(&raw mut dev, ordinal) } != CUDA_SUCCESS {
                continue;
            }
            let mut uuid = [0u8; 16];
            // SAFETY: `uuid` is a 16-byte stack buffer for `CUuuid`.
            if unsafe { (cuda.device_get_uuid)(&raw mut uuid, dev) } == CUDA_SUCCESS && uuid == uuid_target {
                probe_nvenc_session_support(cuda, nvenc, dev)?;
                return Ok(dev);
            }
        }
        Err("no CUDA device matches the Vulkan device UUID".to_owned())
    })
}

#[cfg(target_os = "linux")]
struct CudaCtxGuard {
    cuda: &'static CudaApi,
}

#[cfg(target_os = "linux")]
impl CudaCtxGuard {
    fn push(cuda: &'static CudaApi, ctx: *mut c_void) -> Result<Self, MediaError> {
        // SAFETY: `ctx` is a live CUDA context owned by the encoder or locked readback handle.
        let res = unsafe { (cuda.ctx_push_current)(ctx) };
        if res != CUDA_SUCCESS {
            return Err(MediaError::native(format!("cuCtxPushCurrent_v2 failed with CUDA error {res}")));
        }
        Ok(Self { cuda })
    }
}

#[cfg(target_os = "linux")]
impl Drop for CudaCtxGuard {
    fn drop(&mut self) {
        let mut popped: *mut c_void = std::ptr::null_mut();
        // SAFETY: balances the matching `cuCtxPushCurrent_v2` in `CudaCtxGuard::push`.
        let _ = unsafe { (self.cuda.ctx_pop_current)(&raw mut popped) };
    }
}

#[cfg(target_os = "linux")]
struct RegisteredSlot {
    _owner: Arc<dyn Any + Send + Sync>,
    ext_mem: *mut c_void,
    dev_ptr: u64,
    registered_resource: *mut c_void,
}

#[cfg(target_os = "linux")]
struct FallbackSlot {
    dev_ptr: u64,
    registered_resource: *mut c_void,
    mapped_handle: *mut c_void,
}

#[cfg(target_os = "linux")]
enum EncodedSlot {
    Pool { slot_id: usize, _frame: Frame },
    Fallback { fallback_id: usize },
}

#[cfg(target_os = "linux")]
struct InFlightFrame {
    slot: EncodedSlot,
    bitstream: *mut c_void,
}

#[cfg(target_os = "linux")]
struct NvencGpuResources {
    cuda: &'static CudaApi,
    nvenc: NvencFns,
    cuda_ctx: *mut c_void,
    encoder: *mut c_void,
    pool_slots: Vec<RegisteredSlot>,
    slot_map_refcount: Vec<usize>,
    slot_mapped_handle: Vec<*mut c_void>,
    slot_mapped_fmt: Vec<u32>,
    fallback_slots: Vec<FallbackSlot>,
    free_fallback_slots: VecDeque<usize>,
    all_bitstreams: Vec<*mut c_void>,
    free_bitstreams: VecDeque<*mut c_void>,
    in_flight: VecDeque<InFlightFrame>,
    pool: Option<NvencPixelPool>,
    torn_down: bool,
}

#[cfg(target_os = "linux")]
// SAFETY: constructed on the spawning thread and moved once to the single writer thread; every CUDA/NVENC call pushes and pops `cuda_ctx`.
unsafe impl Send for NvencGpuResources {}

#[cfg(target_os = "linux")]
impl NvencGpuResources {
    fn last_error_detail(&self, context: &str, status: u32) -> MediaError {
        let mut detail = format!("{context} failed with NVENC status {status}");
        if !self.encoder.is_null()
            && let Some(get_last_err) = self.nvenc.get_last_err
        {
            // SAFETY: `self.encoder` is a live NVENC session handle under the active CUDA context.
            let ptr = unsafe { get_last_err(self.encoder) };
            if !ptr.is_null() {
                // SAFETY: `nvEncGetLastErrorString` returns a NUL-terminated string owned by NVENC.
                let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    detail.push_str(": ");
                    detail.push_str(trimmed);
                }
            }
        }
        MediaError::native(detail)
    }

    fn map_pool_slot(&mut self, slot_id: usize) -> Result<(*mut c_void, u32), MediaError> {
        if self.slot_map_refcount[slot_id] == 0 {
            let mut map = build_map_input_resource(self.pool_slots[slot_id].registered_resource);
            // SAFETY: `self.encoder` and `registered_resource` are live under the active CUDA context.
            let status = unsafe { (self.nvenc.map_in)(self.encoder, map.as_mut_ptr()) };
            if status != NV_ENC_SUCCESS {
                return Err(self.last_error_detail("nvEncMapInputResource", status));
            }
            let mapped = map.read_ptr(MAP_MAPPED_RESOURCE_OFFSET);
            let fmt = map.read_u32(MAP_MAPPED_BUFFER_FMT_OFFSET);
            self.slot_mapped_handle[slot_id] = mapped;
            self.slot_mapped_fmt[slot_id] = if fmt == 0 { NV_ENC_BUFFER_FORMAT_NV12 } else { fmt };
        }
        self.slot_map_refcount[slot_id] += 1;
        Ok((self.slot_mapped_handle[slot_id], self.slot_mapped_fmt[slot_id]))
    }

    fn unmap_pool_slot(&mut self, slot_id: usize) {
        if self.slot_map_refcount[slot_id] == 0 {
            return;
        }
        self.slot_map_refcount[slot_id] -= 1;
        if self.slot_map_refcount[slot_id] == 0 {
            let handle = std::mem::replace(&mut self.slot_mapped_handle[slot_id], std::ptr::null_mut());
            if !handle.is_null() && !self.encoder.is_null() {
                // SAFETY: `handle` was returned by `nvEncMapInputResource` and refcount just reached zero.
                let _ = unsafe { (self.nvenc.unmap_in)(self.encoder, handle) };
            }
        }
    }

    fn create_bitstream(&mut self) -> Result<*mut c_void, MediaError> {
        let mut params = build_create_bitstream();
        // SAFETY: `self.encoder` is live and `params` is sized and versioned for `NV_ENC_CREATE_BITSTREAM_BUFFER`.
        let status = unsafe { (self.nvenc.create_bs)(self.encoder, params.as_mut_ptr()) };
        if status != NV_ENC_SUCCESS {
            return Err(self.last_error_detail("nvEncCreateBitstreamBuffer", status));
        }
        let bs = params.read_ptr(BS_BITSTREAM_BUFFER_OFFSET);
        if bs.is_null() {
            return Err(MediaError::native("nvEncCreateBitstreamBuffer returned a null handle"));
        }
        self.all_bitstreams.push(bs);
        Ok(bs)
    }

    fn acquire_fallback_slot(&mut self, size: FrameSize, pitch: u32) -> Result<usize, MediaError> {
        if let Some(id) = self.free_fallback_slots.pop_front() {
            return Ok(id);
        }
        let bytes = nv12_pitched_bytes(pitch, size.height);
        let mut dev_ptr = 0u64;
        // SAFETY: active CUDA context is bound; `dev_ptr` is a live out-parameter.
        let alloc_res = unsafe { (self.cuda.mem_alloc)(&raw mut dev_ptr, bytes) };
        if alloc_res != CUDA_SUCCESS {
            return Err(MediaError::native(format!("cuMemAlloc_v2 failed with CUDA error {alloc_res}")));
        }
        let mut reg = build_register_resource(size, pitch, dev_ptr);
        // SAFETY: `self.encoder` is live and `dev_ptr` holds `bytes` bytes of NV12 pitched memory.
        let status = unsafe { (self.nvenc.reg_res)(self.encoder, reg.as_mut_ptr()) };
        if status != NV_ENC_SUCCESS {
            // SAFETY: frees the just-allocated CUDA buffer on registration failure.
            let _ = unsafe { (self.cuda.mem_free)(dev_ptr) };
            return Err(self.last_error_detail("nvEncRegisterResource (fallback)", status));
        }
        let registered = reg.read_ptr(REG_REGISTERED_RESOURCE_OFFSET);
        let id = self.fallback_slots.len();
        self.fallback_slots.push(FallbackSlot {
            dev_ptr,
            registered_resource: registered,
            mapped_handle: std::ptr::null_mut(),
        });
        Ok(id)
    }

    fn release_encoded_slot(&mut self, slot: EncodedSlot) {
        match slot {
            EncodedSlot::Pool { slot_id, _frame } => {
                self.unmap_pool_slot(slot_id);
                drop(_frame);
            }
            EncodedSlot::Fallback { fallback_id } => {
                let handle =
                    std::mem::replace(&mut self.fallback_slots[fallback_id].mapped_handle, std::ptr::null_mut());
                if !handle.is_null() && !self.encoder.is_null() {
                    // SAFETY: `handle` is mapped on `self.encoder` for this fallback slot.
                    let _ = unsafe { (self.nvenc.unmap_in)(self.encoder, handle) };
                }
                self.free_fallback_slots.push_back(fallback_id);
            }
        }
    }

    fn teardown(&mut self) {
        if self.torn_down {
            return;
        }
        self.torn_down = true;
        if let Some(pool) = &self.pool {
            pool.abort("NVENC encoder closed");
            pool.detach_readback();
        }
        if !self.cuda_ctx.is_null() {
            if let Ok(_guard) = CudaCtxGuard::push(self.cuda, self.cuda_ctx) {
                if !self.encoder.is_null() {
                    for handle in &mut self.slot_mapped_handle {
                        let raw = std::mem::replace(handle, std::ptr::null_mut());
                        if !raw.is_null() {
                            // SAFETY: unmaps a live mapped input resource before unregistering.
                            let _ = unsafe { (self.nvenc.unmap_in)(self.encoder, raw) };
                        }
                    }
                    self.slot_map_refcount.fill(0);
                    for slot in &mut self.fallback_slots {
                        let raw = std::mem::replace(&mut slot.mapped_handle, std::ptr::null_mut());
                        if !raw.is_null() {
                            // SAFETY: unmaps a live mapped fallback resource before unregistering.
                            let _ = unsafe { (self.nvenc.unmap_in)(self.encoder, raw) };
                        }
                    }
                }
                self.in_flight.clear();
                if !self.encoder.is_null() {
                    for bs in self.all_bitstreams.drain(..) {
                        if !bs.is_null() {
                            // SAFETY: `bs` was created on `self.encoder` and is not locked.
                            let _ = unsafe { (self.nvenc.destroy_bs)(self.encoder, bs) };
                        }
                    }
                    self.free_bitstreams.clear();
                    for slot in &mut self.pool_slots {
                        let reg = std::mem::replace(&mut slot.registered_resource, std::ptr::null_mut());
                        if !reg.is_null() {
                            // SAFETY: all mapped references were unmapped above.
                            let _ = unsafe { (self.nvenc.unreg_res)(self.encoder, reg) };
                        }
                    }
                    for slot in &mut self.fallback_slots {
                        let reg = std::mem::replace(&mut slot.registered_resource, std::ptr::null_mut());
                        if !reg.is_null() {
                            // SAFETY: fallback slot was unmapped above.
                            let _ = unsafe { (self.nvenc.unreg_res)(self.encoder, reg) };
                        }
                    }
                    let enc = std::mem::replace(&mut self.encoder, std::ptr::null_mut());
                    // SAFETY: all bitstreams and registered resources have been released.
                    let _ = unsafe { (self.nvenc.destroy_enc)(enc) };
                }
                for slot in &mut self.pool_slots {
                    let ptr = std::mem::take(&mut slot.dev_ptr);
                    if ptr != 0 {
                        // SAFETY: frees the CUDA mapped device pointer before destroying external memory.
                        let _ = unsafe { (self.cuda.mem_free)(ptr) };
                    }
                    let ext = std::mem::replace(&mut slot.ext_mem, std::ptr::null_mut());
                    if !ext.is_null() {
                        // SAFETY: destroys the CUDA external memory before Vulkan owners drop.
                        let _ = unsafe { (self.cuda.destroy_external_memory)(ext) };
                    }
                }
                for slot in &mut self.fallback_slots {
                    let ptr = std::mem::take(&mut slot.dev_ptr);
                    if ptr != 0 {
                        // SAFETY: frees the CUDA fallback allocation under its owning context.
                        let _ = unsafe { (self.cuda.mem_free)(ptr) };
                    }
                }
            }
            let ctx = std::mem::replace(&mut self.cuda_ctx, std::ptr::null_mut());
            // SAFETY: `_guard` was dropped so `ctx` is popped before destruction.
            let _ = unsafe { (self.cuda.ctx_destroy)(ctx) };
        }
        self.in_flight.clear();
        self.fallback_slots.clear();
        self.free_fallback_slots.clear();
        self.pool_slots.clear();
    }
}

#[cfg(target_os = "linux")]
impl Drop for NvencGpuResources {
    fn drop(&mut self) {
        self.teardown();
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
pub struct NvencCancel {
    cancelled: Arc<AtomicBool>,
    pool: NvencPixelPool,
    process: FfmpegProcess,
}

#[cfg(target_os = "linux")]
impl std::fmt::Debug for NvencCancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NvencCancel").field("cancelled", &self.cancelled.load(Ordering::Relaxed)).finish()
    }
}

#[cfg(target_os = "linux")]
impl NvencCancel {
    pub fn kill(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.pool.abort("the encoder was cancelled");
        self.process.kill();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[cfg(target_os = "linux")]
pub struct NvencDirectEncoder {
    config: EncoderConfig,
    pitch: u32,
    pool: NvencPixelPool,
    gpu: NvencGpuResources,
    process: FfmpegProcess,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<String>>,
    cancel: NvencCancel,
    ts_writer: Option<MpegTsWriter>,
    drain_tracker: SyncDrainTracker,
    upload_scratch: Vec<u8>,
    completed_slots: Vec<EncodedSlot>,
    frames_written: u64,
    finished: bool,
}

#[cfg(target_os = "linux")]
impl NvencDirectEncoder {
    pub fn spawn(
        config: EncoderConfig,
        vulkan_device_uuid: [u8; 16],
        mut alloc_slot: impl FnMut(u32, u32, u32) -> Result<ExternalMemorySlotSpec, String>,
    ) -> Result<Self, MediaError> {
        config.validate()?;
        validate_nvenc_direct_config(&config)?;
        if !ffmpeg_installed() {
            return Err(MediaError::ffmpeg_not_found(&ffmpeg_binary()));
        }

        let cuda_device = nvenc_direct_probe(vulkan_device_uuid).map_err(MediaError::native)?;
        let cuda = load_cuda_api().map_err(MediaError::native)?;
        let nvenc_lib = load_nvenc_lib().map_err(MediaError::native)?;
        let nvenc = create_nvenc_fns(nvenc_lib)?;

        let mut cuda_ctx: *mut c_void = std::ptr::null_mut();
        // SAFETY: `cuInit` succeeded in `nvenc_direct_probe`; `cuda_ctx` is a valid out-parameter.
        let ctx_res = unsafe { (cuda.ctx_create)(&raw mut cuda_ctx, 0, cuda_device) };
        if ctx_res != CUDA_SUCCESS || cuda_ctx.is_null() {
            return Err(MediaError::native(format!("cuCtxCreate_v2 failed with CUDA error {ctx_res}")));
        }
        // why: cuCtxCreate_v2 pushes the new context onto the creating thread, so popping keeps thread stacks balanced across encoders.
        let mut popped: *mut c_void = std::ptr::null_mut();
        // SAFETY: pops the context that `cuCtxCreate_v2` just made current on this thread.
        let _ = unsafe { (cuda.ctx_pop_current)(&raw mut popped) };

        let mut gpu = NvencGpuResources {
            cuda,
            nvenc,
            cuda_ctx,
            encoder: std::ptr::null_mut(),
            pool_slots: Vec::new(),
            slot_map_refcount: Vec::new(),
            slot_mapped_handle: Vec::new(),
            slot_mapped_fmt: Vec::new(),
            fallback_slots: Vec::new(),
            free_fallback_slots: VecDeque::new(),
            all_bitstreams: Vec::new(),
            free_bitstreams: VecDeque::new(),
            in_flight: VecDeque::new(),
            pool: None,
            torn_down: false,
        };

        let pitch = nvenc_pitch(config.size.width);
        let min_slot_bytes = nv12_pitched_bytes(pitch, config.size.height) as u64;
        let slot_count = pool_slot_count(&config);
        let encode_guid = codec_guid_for(config.codec)?;
        let preset_guid = preset_guid_for(&config);
        let tuning_info = tuning_info_for(&config);
        let hq = is_hq_mode(&config);
        let bframes = bframe_count(&config, hq);
        let frame_interval_p = bframes as u32 + 1;
        let ts_writer = MpegTsWriter::new(config.codec, config.fps, bframes as u64);

        {
            let _ctx_guard = CudaCtxGuard::push(cuda, gpu.cuda_ctx)?;

            let mut open_params = build_open_session_params(gpu.cuda_ctx);
            let mut encoder: *mut c_void = std::ptr::null_mut();
            // SAFETY: `open_params` is sized and versioned with a live CUDA context; `encoder` is a valid out-parameter.
            let open_status = unsafe { (nvenc.open_session_ex)(open_params.as_mut_ptr(), &raw mut encoder) };
            if open_status != NV_ENC_SUCCESS || encoder.is_null() {
                return Err(MediaError::native(format!(
                    "nvEncOpenEncodeSessionEx failed with NVENC status {open_status}"
                )));
            }
            gpu.encoder = encoder;

            let mut preset_cfg = build_preset_config();
            // SAFETY: `gpu.encoder` is live; `encode_guid` and `preset_guid` match C `GUID` ABI; `preset_cfg` is versioned.
            let preset_status = unsafe {
                (nvenc.get_preset_config_ex)(
                    gpu.encoder,
                    encode_guid,
                    preset_guid,
                    tuning_info,
                    preset_cfg.as_mut_ptr(),
                )
            };
            if preset_status != NV_ENC_SUCCESS {
                return Err(gpu.last_error_detail("nvEncGetEncodePresetConfigEx", preset_status));
            }

            let mut encode_cfg = extract_encode_config(&preset_cfg);
            apply_encode_config(&mut encode_cfg, &config, frame_interval_p)?;
            let mut init_params =
                build_init_params(&config, encode_guid, preset_guid, tuning_info, encode_cfg.as_mut_ptr());
            // SAFETY: `init_params` references live `encode_cfg` for the duration of `nvEncInitializeEncoder`.
            let mut init_status = unsafe { (nvenc.init_enc)(gpu.encoder, init_params.as_mut_ptr()) };
            if init_status != NV_ENC_SUCCESS && config.codec == Codec::Av1 && frame_interval_p > 1 {
                // why: Ada-generation NVENC rejects AV1 B-frames while Blackwell accepts them.
                apply_encode_config(&mut encode_cfg, &config, 1)?;
                init_params.write_ptr(INIT_ENCODE_CONFIG_PTR_OFFSET, encode_cfg.as_mut_ptr());
                // SAFETY: `init_params` and `encode_cfg` remain live and versioned.
                init_status = unsafe { (nvenc.init_enc)(gpu.encoder, init_params.as_mut_ptr()) };
            }
            if init_status != NV_ENC_SUCCESS {
                return Err(gpu.last_error_detail("nvEncInitializeEncoder", init_status));
            }

            let mut pool_meta = Vec::with_capacity(slot_count);
            gpu.pool_slots.reserve(slot_count);
            for slot_index in 0..slot_count {
                let spec = alloc_slot(config.size.width, config.size.height, pitch).map_err(|err| {
                    MediaError::native(format!("allocate external memory slot {slot_index}/{slot_count}: {err}"))
                })?;
                if spec.pitch != pitch {
                    return Err(MediaError::native(format!(
                        "external memory slot pitch {} does not match required {pitch}",
                        spec.pitch
                    )));
                }
                if spec.allocation_size < min_slot_bytes {
                    return Err(MediaError::native(format!(
                        "external memory slot allocation {} is smaller than required {min_slot_bytes} bytes",
                        spec.allocation_size
                    )));
                }
                let handle_desc = CudaExternalMemoryHandleDesc::opaque_fd(spec.fd.as_raw_fd(), spec.allocation_size);
                let mut ext_mem: *mut c_void = std::ptr::null_mut();
                // SAFETY: `handle_desc` describes a valid opaque Vulkan memory fd under the active CUDA context.
                let import_res = unsafe { (cuda.import_external_memory)(&raw mut ext_mem, &raw const handle_desc) };
                if import_res != CUDA_SUCCESS || ext_mem.is_null() {
                    return Err(MediaError::native(format!(
                        "cuImportExternalMemory failed on slot {slot_index} with CUDA error {import_res}"
                    )));
                }
                // why: CUDA takes ownership of OPAQUE_FD only after cuImportExternalMemory succeeds; dropping OwnedFd would double-close it.
                let _ = spec.fd.into_raw_fd();

                let buf_desc = CudaExternalMemoryBufferDesc::whole(spec.allocation_size);
                let mut dev_ptr = 0u64;
                // SAFETY: `ext_mem` is a valid imported external memory of size `spec.allocation_size`.
                let map_res =
                    unsafe { (cuda.external_memory_get_mapped_buffer)(&raw mut dev_ptr, ext_mem, &raw const buf_desc) };
                if map_res != CUDA_SUCCESS || dev_ptr == 0 {
                    // SAFETY: destroys `ext_mem` immediately because it was not pushed to `pool_slots`.
                    let _ = unsafe { (cuda.destroy_external_memory)(ext_mem) };
                    return Err(MediaError::native(format!(
                        "cuExternalMemoryGetMappedBuffer failed on slot {slot_index} with CUDA error {map_res}"
                    )));
                }

                let mut reg = build_register_resource(config.size, pitch, dev_ptr);
                // SAFETY: `dev_ptr` is mapped for at least `min_slot_bytes` bytes under the active CUDA context.
                let reg_status = unsafe { (nvenc.reg_res)(gpu.encoder, reg.as_mut_ptr()) };
                if reg_status != NV_ENC_SUCCESS {
                    // SAFETY: frees mapped pointer and destroys external memory because this slot was not stored.
                    let _ = unsafe { (cuda.mem_free)(dev_ptr) };
                    // SAFETY: destroys `ext_mem` after freeing its mapped pointer.
                    let _ = unsafe { (cuda.destroy_external_memory)(ext_mem) };
                    return Err(gpu.last_error_detail("nvEncRegisterResource", reg_status));
                }
                let registered_resource = reg.read_ptr(REG_REGISTERED_RESOURCE_OFFSET);
                if registered_resource.is_null() {
                    // SAFETY: frees mapped pointer and destroys external memory on null registered handle.
                    let _ = unsafe { (cuda.mem_free)(dev_ptr) };
                    // SAFETY: destroys `ext_mem` after freeing its mapped pointer.
                    let _ = unsafe { (cuda.destroy_external_memory)(ext_mem) };
                    return Err(MediaError::native("nvEncRegisterResource returned a null handle"));
                }

                pool_meta.push(PoolSlotMeta { owner: spec.owner.clone(), dev_ptr });
                gpu.pool_slots.push(RegisteredSlot { _owner: spec.owner, ext_mem, dev_ptr, registered_resource });
            }

            gpu.slot_map_refcount = vec![0; slot_count];
            gpu.slot_mapped_handle = vec![std::ptr::null_mut(); slot_count];
            gpu.slot_mapped_fmt = vec![NV_ENC_BUFFER_FORMAT_NV12; slot_count];

            let bs_count = slot_count;
            gpu.all_bitstreams.reserve(bs_count);
            gpu.free_bitstreams.reserve(bs_count);
            for _ in 0..bs_count {
                let bs = gpu.create_bitstream()?;
                gpu.free_bitstreams.push_back(bs);
            }

            let pool = NvencPixelPool::new(config.size, pitch, pool_meta, ReadbackCuda { cuda, ctx: gpu.cuda_ctx });
            gpu.pool = Some(pool);
        }

        let pool = gpu.pool.clone().expect("pool initialized above");
        let args = muxer_arguments(&config)?;
        let binary = ffmpeg_binary();
        let mut command = Command::new(&binary);
        command.args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        command.process_group(0);
        let mut child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                MediaError::ffmpeg_not_found(&binary)
            } else {
                MediaError::io(format!("spawn {binary}"), error)
            }
        })?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| MediaError::io("ffmpeg muxer stdin", std::io::Error::other("stdin was not piped")))?;
        enlarge_muxer_pipe(&stdin);
        let stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| MediaError::io("ffmpeg muxer stderr", std::io::Error::other("stderr was not piped")))?;
        let process = FfmpegProcess::new(child);
        let stderr = match thread::Builder::new()
            .name("nsh-media-nvenc-mux-stderr".into())
            .spawn(move || read_stderr(stderr_pipe))
        {
            Ok(handle) => handle,
            Err(error) => {
                process.kill();
                let _ = process.wait(None);
                return Err(MediaError::io("spawn the ffmpeg muxer stderr thread", error));
            }
        };

        if config.codec == Codec::Av1 {
            let header = ivf_file_header(config.size, config.fps);
            if let Err(error) = stdin.write_all(&header) {
                drop(stdin);
                let status = process.wait(None);
                let stderr_text = stderr.join().unwrap_or_default();
                return match status {
                    Ok(status) if !status.success() => {
                        Err(MediaError::ffmpeg_failed(status.to_string(), stderr_tail(&stderr_text)))
                    }
                    _ => Err(MediaError::io("write IVF header to ffmpeg muxer", error)),
                };
            }
        }

        let cancel =
            NvencCancel { cancelled: Arc::new(AtomicBool::new(false)), pool: pool.clone(), process: process.clone() };
        Ok(Self {
            config,
            pitch,
            pool,
            gpu,
            process,
            stdin: Some(stdin),
            stderr: Some(stderr),
            cancel,
            ts_writer,
            drain_tracker: SyncDrainTracker::default(),
            upload_scratch: Vec::new(),
            completed_slots: Vec::new(),
            frames_written: 0,
            finished: false,
        })
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.config
    }

    pub fn pool(&self) -> NvencPixelPool {
        self.pool.clone()
    }

    pub fn cancel_handle(&self) -> NvencCancel {
        self.cancel.clone()
    }

    pub fn write_frame(&mut self, frame: &Frame) -> Result<(), MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        if self.cancel.is_cancelled() {
            return Err(MediaError::writer("the encoder was cancelled"));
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

        let matching_zero_copy = frame.nvenc_buffer().filter(|buf| buf.pool_id == self.pool.pool_id());
        if let Some(buf) = matching_zero_copy {
            buf.wait_gpu().map_err(MediaError::native)?;
        }

        let _ctx_guard = CudaCtxGuard::push(self.gpu.cuda, self.gpu.cuda_ctx)?;
        let (encoded_slot, mapped_handle, mapped_fmt) = if let Some(buf) = matching_zero_copy {
            let slot_id = buf.slot_id;
            let (handle, fmt) = self.gpu.map_pool_slot(slot_id)?;
            (EncodedSlot::Pool { slot_id, _frame: frame.clone() }, handle, fmt)
        } else {
            self.prepare_fallback_slot(frame)?
        };

        let bitstream = match self.gpu.free_bitstreams.pop_front() {
            Some(bs) => bs,
            None => match self.gpu.create_bitstream() {
                Ok(bs) => bs,
                Err(err) => {
                    self.gpu.release_encoded_slot(encoded_slot);
                    return Err(err);
                }
            },
        };

        let mut pic =
            build_pic_params(self.config.size, self.pitch, self.frames_written, mapped_handle, bitstream, mapped_fmt);
        // SAFETY: active CUDA context is bound; `mapped_handle` and `bitstream` remain live until drained.
        let status = unsafe { (self.gpu.nvenc.enc_pic)(self.gpu.encoder, pic.as_mut_ptr()) };
        match status {
            NV_ENC_ERR_NEED_MORE_INPUT => {
                self.gpu.in_flight.push_back(InFlightFrame { slot: encoded_slot, bitstream });
                self.frames_written += 1;
                self.drain_tracker.on_need_more_input();
                Ok(())
            }
            NV_ENC_SUCCESS => {
                self.gpu.in_flight.push_back(InFlightFrame { slot: encoded_slot, bitstream });
                self.frames_written += 1;
                let to_drain = self.drain_tracker.on_success();
                self.drain_in_flight(to_drain)
            }
            other => {
                self.gpu.free_bitstreams.push_front(bitstream);
                self.gpu.release_encoded_slot(encoded_slot);
                let error = self.gpu.last_error_detail("nvEncEncodePicture", other);
                self.pool.abort(error.to_string());
                Err(error)
            }
        }
    }

    pub fn finish(mut self) -> Result<EncodeSummary, MediaError> {
        if self.finished {
            return Err(MediaError::writer("the encoder is already finishing"));
        }
        if self.cancel.is_cancelled() {
            self.finished = true;
            self.pool.abort("the encoder was cancelled");
            drop(self.stdin.take());
            self.process.kill();
            let _ = self.process.wait(None);
            let _ = self.take_stderr();
            self.gpu.teardown();
            return Err(MediaError::writer("the encoder was cancelled"));
        }

        let flush_result = (|| -> Result<(), MediaError> {
            let _ctx_guard = CudaCtxGuard::push(self.gpu.cuda, self.gpu.cuda_ctx)?;
            let mut eos = build_eos_pic_params();
            // SAFETY: active CUDA context is bound; `eos` signals end-of-stream to flush buffered pictures.
            let status = unsafe { (self.gpu.nvenc.enc_pic)(self.gpu.encoder, eos.as_mut_ptr()) };
            if status != NV_ENC_SUCCESS {
                return Err(self.gpu.last_error_detail("nvEncEncodePicture (EOS)", status));
            }
            let remaining = self.gpu.in_flight.len();
            self.drain_in_flight(remaining)?;
            Ok(())
        })();

        drop(self.stdin.take());
        self.gpu.teardown();

        if let Err(err) = flush_result {
            self.finished = true;
            self.process.kill();
            let _ = self.process.wait(None);
            let _ = self.take_stderr();
            return Err(err);
        }

        let status = self.process.wait(None).map_err(|error| MediaError::io("wait for ffmpeg muxer", error))?;
        let stderr = self.take_stderr();
        self.finished = true;
        if !status.success() {
            return Err(Self::muxer_failure(status, &stderr));
        }
        if self.frames_written != self.config.frames {
            return Err(MediaError::writer(format!(
                "the encoder received {} of {} frames",
                self.frames_written, self.config.frames
            )));
        }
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

    fn prepare_fallback_slot(&mut self, frame: &Frame) -> Result<(EncodedSlot, *mut c_void, u32), MediaError> {
        let size = self.config.size;
        let pitch = self.pitch;
        match frame.layout() {
            FrameLayout::Nv12 => pack_nv12_pitched(frame.data(), size, pitch, &mut self.upload_scratch),
            FrameLayout::Yuv420p => pack_yuv420p_to_nv12_pitched(frame.data(), size, pitch, &mut self.upload_scratch),
            FrameLayout::Rgba => {
                let bytes = nv12_pitched_bytes(pitch, size.height);
                self.upload_scratch.resize(bytes, 0);
                crate::yuv::nv12_from_straight_strided(
                    frame.data(),
                    size.width as usize,
                    size.height as usize,
                    pitch as usize,
                    &mut self.upload_scratch,
                )?;
            }
        }
        let fallback_id = self.gpu.acquire_fallback_slot(size, pitch)?;
        let dev_ptr = self.gpu.fallback_slots[fallback_id].dev_ptr;
        // SAFETY: active CUDA context is bound; `dev_ptr` holds `upload_scratch.len()` bytes.
        let copy_res = unsafe {
            (self.gpu.cuda.memcpy_htod)(dev_ptr, self.upload_scratch.as_ptr().cast(), self.upload_scratch.len())
        };
        if copy_res != CUDA_SUCCESS {
            self.gpu.free_fallback_slots.push_back(fallback_id);
            return Err(MediaError::native(format!("cuMemcpyHtoD_v2 failed with CUDA error {copy_res}")));
        }
        let mut map = build_map_input_resource(self.gpu.fallback_slots[fallback_id].registered_resource);
        // SAFETY: `self.gpu.encoder` and the fallback registered resource are live under the active CUDA context.
        let status = unsafe { (self.gpu.nvenc.map_in)(self.gpu.encoder, map.as_mut_ptr()) };
        if status != NV_ENC_SUCCESS {
            self.gpu.free_fallback_slots.push_back(fallback_id);
            return Err(self.gpu.last_error_detail("nvEncMapInputResource (fallback)", status));
        }
        let handle = map.read_ptr(MAP_MAPPED_RESOURCE_OFFSET);
        let fmt = map.read_u32(MAP_MAPPED_BUFFER_FMT_OFFSET);
        self.gpu.fallback_slots[fallback_id].mapped_handle = handle;
        let resolved_fmt = if fmt == 0 { NV_ENC_BUFFER_FORMAT_NV12 } else { fmt };
        Ok((EncodedSlot::Fallback { fallback_id }, handle, resolved_fmt))
    }

    fn drain_in_flight(&mut self, count: usize) -> Result<(), MediaError> {
        let to_drain = count.min(self.gpu.in_flight.len());
        let mut completed_slots = std::mem::take(&mut self.completed_slots);
        completed_slots.clear();
        let result = (|| -> Result<(), MediaError> {
            for _ in 0..to_drain {
                let Some(entry) = self.gpu.in_flight.pop_front() else {
                    break;
                };
                let mut lock = build_lock_bitstream(entry.bitstream);
                // SAFETY: `entry.bitstream` is a live bitstream buffer that NVENC finished writing.
                let lock_status = unsafe { (self.gpu.nvenc.lock_bs)(self.gpu.encoder, lock.as_mut_ptr()) };
                if lock_status != NV_ENC_SUCCESS {
                    self.gpu.free_bitstreams.push_back(entry.bitstream);
                    completed_slots.push(entry.slot);
                    let err = self.gpu.last_error_detail("nvEncLockBitstream", lock_status);
                    self.pool.abort(err.to_string());
                    return Err(err);
                }

                let size_bytes = lock.read_u32(LOCK_BITSTREAM_SIZE_OFFSET);
                let output_ts = lock.read_u64(LOCK_OUTPUT_TIMESTAMP_OFFSET);
                let data_ptr = lock.read_ptr(LOCK_BITSTREAM_PTR_OFFSET);

                let write_result: Result<(), MediaError> = if size_bytes > 0 {
                    if data_ptr.is_null() {
                        Err(MediaError::native("nvEncLockBitstream returned a null bitstream pointer"))
                    } else {
                        // SAFETY: `data_ptr` is valid for `size_bytes` bytes until `nvEncUnlockBitstream` is called below.
                        let bytes = unsafe { std::slice::from_raw_parts(data_ptr.cast::<u8>(), size_bytes as usize) };
                        self.write_bitstream_packet(bytes, output_ts)
                    }
                } else {
                    Ok(())
                };

                // SAFETY: balances the successful `nvEncLockBitstream` above.
                let unlock_status = unsafe { (self.gpu.nvenc.unlock_bs)(self.gpu.encoder, entry.bitstream) };
                self.gpu.free_bitstreams.push_back(entry.bitstream);
                completed_slots.push(entry.slot);

                write_result?;
                if unlock_status != NV_ENC_SUCCESS {
                    let err = self.gpu.last_error_detail("nvEncUnlockBitstream", unlock_status);
                    self.pool.abort(err.to_string());
                    return Err(err);
                }
            }
            Ok(())
        })();
        for slot in completed_slots.drain(..) {
            self.gpu.release_encoded_slot(slot);
        }
        self.completed_slots = completed_slots;
        result
    }

    fn write_bitstream_packet(&mut self, bytes: &[u8], output_ts: u64) -> Result<(), MediaError> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(MediaError::writer("the encoder is already finishing"));
        };
        let io_result = if let Some(ts_writer) = self.ts_writer.as_mut() {
            let packets = ts_writer.packetize_frame(bytes, output_ts);
            stdin.write_all(packets)
        } else if self.config.codec == Codec::Av1 {
            let header = ivf_frame_header(bytes.len() as u32, output_ts);
            write_all_vectored(stdin, &header, bytes)
        } else {
            stdin.write_all(bytes)
        };
        match io_result {
            Ok(()) => Ok(()),
            Err(error) => Err(self.stop_after_io_error(error)),
        }
    }

    fn stop_after_io_error(&mut self, error: std::io::Error) -> MediaError {
        self.finished = true;
        self.pool.abort("ffmpeg muxer failed");
        drop(self.stdin.take());
        let status = self.process.wait(None);
        let stderr = self.take_stderr();
        match status {
            Ok(status) if !status.success() => Self::muxer_failure(status, &stderr),
            _ => MediaError::io("write bitstream to ffmpeg muxer", error),
        }
    }

    fn muxer_failure(status: ExitStatus, stderr: &str) -> MediaError {
        MediaError::ffmpeg_failed(status.to_string(), stderr_tail(stderr))
    }

    fn take_stderr(&mut self) -> String {
        self.stderr.take().and_then(|handle| handle.join().ok()).unwrap_or_default()
    }
}

#[cfg(target_os = "linux")]
impl Drop for NvencDirectEncoder {
    fn drop(&mut self) {
        self.pool.abort("the encoder stopped");
        if !self.finished {
            drop(self.stdin.take());
            self.process.kill();
            let _ = self.process.wait(None);
            if let Some(handle) = self.stderr.take() {
                let _ = handle.join();
            }
        }
        self.gpu.teardown();
    }
}

#[cfg(any(target_os = "linux", test))]
fn write_all_vectored(writer: &mut impl std::io::Write, mut first: &[u8], mut second: &[u8]) -> std::io::Result<()> {
    use std::io::{ErrorKind, IoSlice};

    while !first.is_empty() {
        let bufs = [IoSlice::new(first), IoSlice::new(second)];
        match writer.write_vectored(&bufs) {
            Ok(0) => return Err(std::io::Error::new(ErrorKind::WriteZero, "failed to write whole vectored buffer")),
            Ok(n) if n >= first.len() => {
                let rem = n - first.len();
                first = &[];
                second = &second[rem..];
            }
            Ok(n) => first = &first[n..],
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    writer.write_all(second)
}

#[cfg(target_os = "linux")]
fn enlarge_muxer_pipe(pipe: &ChildStdin) {
    const PIPE_BUF_SIZES: [libc::c_int; 3] = [4 << 20, 1 << 20, 512 << 10];
    // SAFETY: `pipe` is an open pipe fd and `F_SETPIPE_SZ` accepts a single `c_int` byte count.
    unsafe {
        for size in PIPE_BUF_SIZES {
            if libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, size) >= 0 {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        mem::{align_of, offset_of, size_of},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        thread,
        time::Duration,
    };

    use super::*;

    fn test_config(output: &str, codec: Codec, frames: u64) -> EncoderConfig {
        EncoderConfig::new(output, FrameSize::new(1920, 1080), Fps::new(30, 1), frames, codec)
    }

    #[test]
    fn write_all_vectored_handles_partial_and_interrupted_writes() {
        use std::io::{Error, ErrorKind, IoSlice, Write};

        struct ChunkedWriter {
            limit: usize,
            interrupt_every: usize,
            calls: usize,
            out: Vec<u8>,
        }

        impl Write for ChunkedWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.calls += 1;
                if self.calls.is_multiple_of(self.interrupt_every) {
                    return Err(Error::new(ErrorKind::Interrupted, "eintr"));
                }
                let take = buf.len().min(self.limit);
                self.out.extend_from_slice(&buf[..take]);
                Ok(take)
            }

            fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> std::io::Result<usize> {
                self.calls += 1;
                if self.calls.is_multiple_of(self.interrupt_every) {
                    return Err(Error::new(ErrorKind::Interrupted, "eintr"));
                }
                let mut left = self.limit;
                let mut written = 0;
                for slice in bufs {
                    if left == 0 {
                        break;
                    }
                    let take = slice.len().min(left);
                    self.out.extend_from_slice(&slice[..take]);
                    left -= take;
                    written += take;
                }
                Ok(written)
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let header = ivf_frame_header(9, 42);
        let payload = b"av1-frame";
        for limit in [1, 5, 12, 15, 64] {
            let mut writer = ChunkedWriter { limit, interrupt_every: 3, calls: 0, out: Vec::new() };
            write_all_vectored(&mut writer, &header, payload).unwrap();
            let mut expected = Vec::new();
            expected.extend_from_slice(&header);
            expected.extend_from_slice(payload);
            assert_eq!(writer.out, expected, "limit={limit}");
        }
    }

    #[test]
    fn abi_struct_sizes_and_versions_match_blackwell_headers() {
        assert_eq!(size_of::<FnListBuf>(), 2552);
        assert_eq!(size_of::<OpenSessionBuf>(), 1552);
        assert_eq!(size_of::<PresetConfigBuf>(), 5128);
        assert_eq!(size_of::<EncodeConfigBuf>(), 3584);
        assert_eq!(size_of::<InitParamsBuf>(), 1808);
        assert_eq!(size_of::<RegisterResourceBuf>(), 1536);
        assert_eq!(size_of::<MapInputResourceBuf>(), 1544);
        assert_eq!(size_of::<CreateBitstreamBuf>(), 776);
        assert_eq!(size_of::<PicParamsBuf>(), 3360);
        assert_eq!(size_of::<LockBitstreamBuf>(), 1552);

        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(align_of::<Guid>(), 4);
        assert_eq!(NV_ENC_CODEC_H264_GUID.to_bytes()[0..4], [0x62, 0x27, 0xc8, 0x6b]);
        assert_eq!(NV_ENC_CODEC_HEVC_GUID.to_bytes()[0..4], [0x88, 0xdc, 0x0c, 0x79]);
        assert_eq!(NV_ENC_CODEC_AV1_GUID.to_bytes()[0..4], [0x89, 0x22, 0x35, 0x0a]);

        assert_eq!(size_of::<CudaExternalMemoryHandleDesc>(), 104);
        assert_eq!(align_of::<CudaExternalMemoryHandleDesc>(), 8);
        assert_eq!(offset_of!(CudaExternalMemoryHandleDesc, handle_type), 0);
        assert_eq!(offset_of!(CudaExternalMemoryHandleDesc, fd), 8);
        assert_eq!(offset_of!(CudaExternalMemoryHandleDesc, size), 24);
        assert_eq!(offset_of!(CudaExternalMemoryHandleDesc, flags), 32);
        assert_eq!(offset_of!(CudaExternalMemoryHandleDesc, reserved), 36);
        let handle = CudaExternalMemoryHandleDesc::opaque_fd(42, 4096);
        assert_eq!((handle.handle_type, handle.fd, handle.size, handle.flags), (1, 42, 4096, 0));

        assert_eq!(size_of::<CudaExternalMemoryBufferDesc>(), 88);
        assert_eq!(align_of::<CudaExternalMemoryBufferDesc>(), 8);
        assert_eq!(offset_of!(CudaExternalMemoryBufferDesc, offset), 0);
        assert_eq!(offset_of!(CudaExternalMemoryBufferDesc, size), 8);
        assert_eq!(offset_of!(CudaExternalMemoryBufferDesc, flags), 16);
        assert_eq!(offset_of!(CudaExternalMemoryBufferDesc, reserved), 20);
        let buf = CudaExternalMemoryBufferDesc::whole(4096);
        assert_eq!((buf.offset, buf.size, buf.flags), (0, 4096, 0));

        let fn_list = FnListBuf::new_versioned(NV_ENCODE_API_FUNCTION_LIST_VER);
        assert_eq!(fn_list.read_u32(0), 0x7102_000c);
        assert_eq!(
            [
                FN_IDX_INIT_ENC,
                FN_IDX_CREATE_BS,
                FN_IDX_DESTROY_BS,
                FN_IDX_ENC_PIC,
                FN_IDX_LOCK_BS,
                FN_IDX_UNLOCK_BS,
                FN_IDX_MAP_IN,
                FN_IDX_UNMAP_IN,
                FN_IDX_DESTROY_ENC,
                FN_IDX_OPEN_SESSION_EX,
                FN_IDX_REG_RES,
                FN_IDX_UNREG_RES,
                FN_IDX_GET_LAST_ERR,
                FN_IDX_GET_PRESET_CONFIG_EX,
            ],
            [12, 15, 16, 17, 18, 19, 26, 27, 28, 30, 31, 32, 38, 40]
        );
    }

    #[test]
    fn open_register_map_pic_and_lock_struct_offsets_match_spec() {
        let fake_ctx = 0x1234_5678_9abcusize as *mut std::ffi::c_void;
        let open = build_open_session_params(fake_ctx);
        assert_eq!(open.read_u32(0), 0x7101_000c);
        assert_eq!(open.read_u32(4), 1);
        assert_eq!(open.read_ptr(8), fake_ctx);
        assert_eq!(open.read_u32(24), 0x0100_000c);

        let preset = build_preset_config();
        assert_eq!(preset.read_u32(0), 0xf104_000c);
        assert_eq!(preset.read_u32(8), 0xf108_000c);

        let reg = build_register_resource(FrameSize::new(1920, 1080), 2048, 0xdead_beef);
        assert_eq!(reg.read_u32(0), 0x7104_000c);
        assert_eq!(reg.read_u32(4), 1);
        assert_eq!(reg.read_u32(8), 1920);
        assert_eq!(reg.read_u32(12), 1080);
        assert_eq!(reg.read_u32(16), 2048);
        assert_eq!(reg.read_u32(20), 0);
        assert_eq!(reg.read_u64(24), 0xdead_beef);
        assert_eq!(REG_REGISTERED_RESOURCE_OFFSET, 32);
        assert_eq!(reg.read_ptr(REG_REGISTERED_RESOURCE_OFFSET), std::ptr::null_mut());
        assert_eq!(reg.read_u32(40), 0x1);
        assert_eq!(reg.read_u32(44), 0);

        let fake_reg = 0xaaaausize as *mut std::ffi::c_void;
        let map = build_map_input_resource(fake_reg);
        assert_eq!(map.read_u32(0), 0x7104_000c);
        assert_eq!(map.read_ptr(16), fake_reg);
        assert_eq!(MAP_MAPPED_RESOURCE_OFFSET, 24);
        assert_eq!(MAP_MAPPED_BUFFER_FMT_OFFSET, 32);
        assert_eq!(map.read_ptr(MAP_MAPPED_RESOURCE_OFFSET), std::ptr::null_mut());
        assert_eq!(map.read_u32(MAP_MAPPED_BUFFER_FMT_OFFSET), 0);

        let bs = build_create_bitstream();
        assert_eq!(bs.read_u32(0), 0x7101_000c);
        assert_eq!(BS_BITSTREAM_BUFFER_OFFSET, 16);
        assert_eq!(bs.read_ptr(BS_BITSTREAM_BUFFER_OFFSET), std::ptr::null_mut());

        let fake_in = 0xbbbbusize as *mut std::ffi::c_void;
        let fake_bs = 0xccccusize as *mut std::ffi::c_void;
        let pic = build_pic_params(FrameSize::new(1920, 1080), 2048, 7, fake_in, fake_bs, NV_ENC_BUFFER_FORMAT_NV12);
        assert_eq!(pic.read_u32(0), 0xf106_000c);
        assert_eq!(pic.read_u32(4), 1920);
        assert_eq!(pic.read_u32(8), 1080);
        assert_eq!(pic.read_u32(12), 2048);
        assert_eq!(pic.read_u32(16), 0);
        assert_eq!(pic.read_u32(20), 7);
        assert_eq!(pic.read_u64(24), 7);
        assert_eq!(pic.read_u64(32), 1);
        assert_eq!(pic.read_ptr(40), fake_in);
        assert_eq!(pic.read_ptr(48), fake_bs);
        assert_eq!(pic.read_u32(64), 0x1);
        assert_eq!(pic.read_u32(68), 1);
        assert_eq!(pic.read_u32(72), 0);

        let eos = build_eos_pic_params();
        assert_eq!(eos.read_u32(0), 0xf106_000c);
        assert_eq!(eos.read_u32(16), NV_ENC_PIC_FLAG_EOS);

        let lock = build_lock_bitstream(fake_bs);
        assert_eq!(lock.read_u32(0), 0xf101_000c);
        assert_eq!(lock.read_ptr(8), fake_bs);
        assert_eq!(lock.read_u32(LOCK_BITSTREAM_SIZE_OFFSET), 0);
        assert_eq!(lock.read_u64(LOCK_OUTPUT_TIMESTAMP_OFFSET), 0);
        assert_eq!(lock.read_ptr(LOCK_BITSTREAM_PTR_OFFSET), std::ptr::null_mut());
        assert_eq!(lock.read_u32(LOCK_PICTURE_TYPE_OFFSET), 0);
    }

    #[test]
    fn encode_config_populates_hq_rc_vui_and_codec_bitfields() {
        let h264_cfg = test_config("out.mp4", Codec::H264, 120);
        let mut preset = build_preset_config();
        let mut cfg = extract_encode_config(&preset);
        apply_encode_config(&mut cfg, &h264_cfg, 5).unwrap();

        assert_eq!(cfg.read_u32(0), NV_ENC_CONFIG_VER);
        assert_eq!(&cfg.as_bytes()[4..20], &NV_ENC_H264_PROFILE_HIGH_GUID.to_bytes());
        assert_eq!(cfg.read_u32(20), DEFAULT_GOP_LENGTH);
        assert_eq!(cfg.read_u32(24), 5);
        assert_eq!(cfg.read_u32(40 + 4), NV_ENC_PARAMS_RC_VBR);
        assert_eq!(cfg.read_u32(40 + 20), 0);
        let rc_flags = cfg.read_u32(40 + 36);
        assert_ne!(rc_flags & RC_FLAG_ENABLE_AQ, 0);
        assert_ne!(rc_flags & RC_FLAG_ENABLE_LOOKAHEAD, 0);
        assert_eq!(rc_flags & RC_FLAG_ENABLE_TEMPORAL_AQ, 0);
        assert_eq!((rc_flags & RC_FLAG_AQ_STRENGTH_MASK) >> RC_FLAG_AQ_STRENGTH_SHIFT, 8);
        assert_eq!(cfg.read_u8(40 + 88), 24);
        assert_eq!(cfg.read_u8(40 + 89), 0);
        assert_eq!(cfg.read_u16(40 + 90), 32);
        assert_eq!(cfg.read_u32(40 + 100), NV_ENC_TWO_PASS_FULL_RESOLUTION);

        assert_ne!(cfg.read_u32(168) & H264_FLAG_REPEAT_SPS_PPS, 0);
        assert_eq!(cfg.read_u32(168 + 8), DEFAULT_GOP_LENGTH);
        assert_eq!(cfg.read_u32(168 + 200), NV_ENC_BFRAME_REF_MODE_MIDDLE);
        assert_eq!(cfg.read_u32(168 + 72 + 8), 1);
        assert_eq!(cfg.read_u32(168 + 72 + 16), 0);
        assert_eq!(cfg.read_u32(168 + 72 + 20), 1);
        assert_eq!(cfg.read_u32(168 + 72 + 24), 1);
        assert_eq!(cfg.read_u32(168 + 72 + 28), 1);
        assert_eq!(cfg.read_u32(168 + 72 + 32), 1);

        let hevc_cfg = test_config("out.mp4", Codec::Hevc, 60);
        let mut hevc = extract_encode_config(&preset);
        apply_encode_config(&mut hevc, &hevc_cfg, 5).unwrap();
        assert_eq!(&hevc.as_bytes()[4..20], &NV_ENC_HEVC_PROFILE_MAIN_GUID.to_bytes());
        assert_eq!(hevc.read_u8(40 + 88), 24);
        assert_eq!(hevc.read_u32(168 + 16) & HEVC_FLAG_REPEAT_SPS_PPS, HEVC_FLAG_REPEAT_SPS_PPS);
        assert_eq!(hevc.read_u32(168 + 16) & HEVC_PIXEL_BIT_DEPTH_MASK, 0);
        assert_eq!(hevc.read_u32(168 + 20), DEFAULT_GOP_LENGTH);
        assert_eq!(hevc.read_u32(168 + 180), NV_ENC_BFRAME_REF_MODE_MIDDLE);
        assert_eq!(hevc.read_u32(168 + 64 + 24), 1);
        assert_eq!(hevc.read_u32(168 + 64 + 28), 1);
        assert_eq!(hevc.read_u32(168 + 64 + 32), 1);

        let av1_cfg = test_config("out.mp4", Codec::Av1, 60);
        preset.write_u32(8 + 168 + 16, AV1_INPUT_BIT_DEPTH_MASK | AV1_PIXEL_BIT_DEPTH_MASK);
        let mut av1 = extract_encode_config(&preset);
        apply_encode_config(&mut av1, &av1_cfg, 5).unwrap();
        assert_eq!(&av1.as_bytes()[4..20], &NV_ENC_AV1_PROFILE_MAIN_GUID.to_bytes());
        assert_eq!(av1.read_u8(40 + 88), 35);
        assert_eq!(av1.read_u32(40 + 36) & RC_FLAG_ENABLE_TEMPORAL_AQ, 0);
        assert_eq!(av1.read_u32(168 + 16) & AV1_FLAG_REPEAT_SEQ_HDR, AV1_FLAG_REPEAT_SEQ_HDR);
        assert_eq!(av1.read_u32(168 + 16) & (AV1_INPUT_BIT_DEPTH_MASK | AV1_PIXEL_BIT_DEPTH_MASK), 0);
        assert_eq!(av1.read_u32(168 + 20), DEFAULT_GOP_LENGTH);
        assert_eq!(av1.read_u32(168 + 68), 1);
        assert_eq!(av1.read_u32(168 + 72), 1);
        assert_eq!(av1.read_u32(168 + 76), 1);

        let init = build_init_params(
            &h264_cfg,
            codec_guid_for(Codec::H264).unwrap(),
            preset_guid_for(&h264_cfg),
            tuning_info_for(&h264_cfg),
            cfg.words.as_mut_ptr().cast(),
        );
        assert_eq!(init.read_u32(0), NV_ENC_INITIALIZE_PARAMS_VER);
        assert_eq!(&init.as_bytes()[4..20], &NV_ENC_CODEC_H264_GUID.to_bytes());
        assert_eq!(&init.as_bytes()[20..36], &NV_ENC_PRESET_P7_GUID.to_bytes());
        assert_eq!(init.read_u32(36), 1920);
        assert_eq!(init.read_u32(40), 1080);
        assert_eq!(init.read_u32(44), 1920);
        assert_eq!(init.read_u32(48), 1080);
        assert_eq!(init.read_u32(52), 30);
        assert_eq!(init.read_u32(56), 1);
        assert_eq!(init.read_u32(60), 0);
        assert_eq!(init.read_u32(64), 1);
        assert_eq!(init.read_u32(96), 1920);
        assert_eq!(init.read_u32(100), 1080);
        assert_eq!(init.read_u32(136), NV_ENC_TUNING_INFO_HIGH_QUALITY);
        assert_eq!(init.read_u32(140), NV_ENC_BUFFER_FORMAT_NV12);
    }

    #[test]
    fn lossless_bitrate_max_rate_draft_and_gop_one_configure_expected_modes() {
        let mut lossless = test_config("out.mp4", Codec::H264, 30);
        lossless.crf = Some(0);
        lossless.hardware = Hardware::Nvenc;
        assert!(nvenc_direct_supports_config(&lossless));
        assert_eq!(tuning_info_for(&lossless), NV_ENC_TUNING_INFO_LOSSLESS);
        let mut cfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
        apply_encode_config(&mut cfg, &lossless, 1).unwrap();
        assert_eq!(cfg.read_u32(40 + 4), NV_ENC_PARAMS_RC_CONSTQP);
        assert_eq!(cfg.read_u32(40 + 8), 0);
        assert_eq!(cfg.read_u32(40 + 12), 0);
        assert_eq!(cfg.read_u32(40 + 16), 0);
        assert_eq!(cfg.read_u16(40 + 90), 0);
        assert_eq!(cfg.read_u32(40 + 100), 0);

        let mut bitrate = test_config("out.mp4", Codec::H264, 30);
        bitrate.bitrate = Some(8_000_000);
        bitrate.max_rate = Some(12_000_000);
        bitrate.gop = Some(1);
        let mut bcfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
        apply_encode_config(&mut bcfg, &bitrate, 1).unwrap();
        assert_eq!(bcfg.read_u32(20), 1);
        assert_eq!(bcfg.read_u32(24), 1);
        assert_eq!(bcfg.read_u32(40 + 20), 8_000_000);
        assert_eq!(bcfg.read_u32(40 + 24), 12_000_000);
        assert_eq!(bcfg.read_u32(40 + 28), 24_000_000);
        assert_eq!(bcfg.read_u32(168 + 200), 0);
        assert_eq!(bcfg.read_u16(40 + 90), 0);

        let mut default_vbr_cq = test_config("out.mp4", Codec::H264, 30);
        default_vbr_cq.size = FrameSize::new(3840, 2160);
        default_vbr_cq.fps = Fps::new(60, 1);
        default_vbr_cq.crf = None;
        default_vbr_cq.bitrate = None;
        let mut scfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
        apply_encode_config(&mut scfg, &default_vbr_cq, 1).unwrap();
        assert_eq!(scfg.read_u32(40 + 4), NV_ENC_PARAMS_RC_VBR);
        assert_eq!(scfg.read_u32(40 + 20), 0);
        assert_eq!(scfg.read_u32(40 + 24), 0);
        assert_eq!(scfg.read_u8(40 + 88), nvenc_cq(Codec::H264, None));

        let mut bitrate_only = test_config("out.mp4", Codec::H264, 30);
        bitrate_only.bitrate = Some(15_000_000);
        bitrate_only.max_rate = None;
        let mut bocfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
        apply_encode_config(&mut bocfg, &bitrate_only, 1).unwrap();
        assert_eq!(bocfg.read_u32(40 + 20), 15_000_000);
        assert_eq!(bocfg.read_u32(40 + 24), 15_000_000);

        let probe_cache = Mutex::new(Vec::new());
        let calls = AtomicUsize::new(0);
        let a100_uuid = [0xA1; 16];
        let rtx_uuid = [0x40; 16];
        let first_err = probe_cached_with(&probe_cache, a100_uuid, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("no NVENC silicon".to_owned())
        });
        assert!(first_err.is_err());
        let second_err = probe_cached_with(&probe_cache, a100_uuid, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        });
        assert_eq!(second_err, first_err);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let first_ok = probe_cached_with(&probe_cache, rtx_uuid, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        });
        assert_eq!(first_ok, Ok(1));
        let second_ok = probe_cached_with(&probe_cache, rtx_uuid, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("should not run".to_owned())
        });
        assert_eq!(second_ok, Ok(1));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let mut draft = test_config("out.mp4", Codec::H264, 120);
        draft.draft = true;
        assert_eq!(preset_guid_for(&draft), NV_ENC_PRESET_P1_GUID);
        assert_eq!(tuning_info_for(&draft), NV_ENC_TUNING_INFO_LOW_LATENCY);
        assert!(!is_hq_mode(&draft));
        assert_eq!(pool_slot_count(&draft), 60);

        let mut ull = test_config("out.mp4", Codec::H264, 120);
        ull.tune = Some(Tune::ZeroLatency);
        assert_eq!(tuning_info_for(&ull), NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY);
        assert!(!is_hq_mode(&ull));

        let preset_pairs = [
            (Preset::UltraFast, NV_ENC_PRESET_P1_GUID),
            (Preset::SuperFast, NV_ENC_PRESET_P2_GUID),
            (Preset::VeryFast, NV_ENC_PRESET_P3_GUID),
            (Preset::Faster, NV_ENC_PRESET_P3_GUID),
            (Preset::Fast, NV_ENC_PRESET_P4_GUID),
            (Preset::Medium, NV_ENC_PRESET_P5_GUID),
            (Preset::Slow, NV_ENC_PRESET_P6_GUID),
            (Preset::Slower, NV_ENC_PRESET_P7_GUID),
            (Preset::VerySlow, NV_ENC_PRESET_P7_GUID),
        ];
        for (preset, expected) in preset_pairs {
            let mut c = test_config("out.mp4", Codec::H264, 30);
            c.preset = Some(preset);
            assert_eq!(preset_guid_for(&c), expected);
        }
    }

    #[test]
    fn cq_calibration_pitch_alignment_and_pool_sizing() {
        assert_eq!(nvenc_cq(Codec::H264, None), 24);
        assert_eq!(nvenc_cq(Codec::H264, Some(17)), 23);
        assert_eq!(nvenc_cq(Codec::H264, Some(50)), 51);
        assert_eq!(nvenc_cq(Codec::H264, Some(0)), 6);

        assert_eq!(nvenc_cq(Codec::Hevc, None), 24);
        assert_eq!(nvenc_cq(Codec::Hevc, Some(17)), 23);

        assert_eq!(nvenc_cq(Codec::Av1, None), 35);
        assert_eq!(nvenc_cq(Codec::Av1, Some(0)), 1);
        assert_eq!(nvenc_cq(Codec::Av1, Some(1)), 1);
        assert_eq!(nvenc_cq(Codec::Av1, Some(17)), 27);
        assert_eq!(nvenc_cq(Codec::Av1, Some(18)), 29);
        assert_eq!(nvenc_cq(Codec::Av1, Some(32)), 35);
        assert_eq!(nvenc_cq(Codec::Av1, Some(63)), 51);

        assert_eq!(nvenc_pitch(1), 256);
        assert_eq!(nvenc_pitch(256), 256);
        assert_eq!(nvenc_pitch(1920), 2048);
        assert_eq!(nvenc_pitch(3840), 3840);
        assert_eq!(nv12_pitched_bytes(2048, 1080), 2048 * 1080 * 3 / 2);

        let long_hq = test_config("out.mp4", Codec::H264, 300);
        assert_eq!(pool_slot_count(&long_hq), 96);

        let portrait_1080p =
            EncoderConfig::new("out.mp4", FrameSize::new(1080, 1920), Fps::new(30, 1), 1753, Codec::H264);
        assert_eq!(pool_slot_count(&portrait_1080p), 96);

        let uhd_4k = EncoderConfig::new("out.mp4", FrameSize::new(3840, 2160), Fps::new(30, 1), 300, Codec::Hevc);
        assert_eq!(pool_slot_count(&uhd_4k), 56);

        let single_frame = test_config("out.mp4", Codec::H264, 1);
        assert_eq!(lookahead_depth(&single_frame, true), 0);
        assert_eq!(pool_slot_count(&single_frame), 64);

        let mut gop2 = test_config("out.mp4", Codec::H264, 120);
        gop2.gop = Some(2);
        assert_eq!(bframe_count(&gop2, true), 1);
        assert_eq!(lookahead_depth(&gop2, true), 2);
        let mut gop2_cfg = EncodeConfigBuf::new_versioned(NV_ENC_CONFIG_VER);
        apply_encode_config(&mut gop2_cfg, &gop2, 2).unwrap();
        assert_eq!(gop2_cfg.read_u32(168 + 200), 0);

        let mut draft_with_preset = test_config("out.mp4", Codec::H264, 120);
        draft_with_preset.draft = true;
        draft_with_preset.preset = Some(Preset::Fast);
        assert!(is_hq_mode(&draft_with_preset));
        assert_eq!(preset_guid_for(&draft_with_preset), NV_ENC_PRESET_P4_GUID);
        assert_eq!(tuning_info_for(&draft_with_preset), NV_ENC_TUNING_INFO_HIGH_QUALITY);
    }

    #[test]
    fn ivf_file_and_frame_headers_serialize_little_endian() {
        let header = ivf_file_header(FrameSize::new(1920, 1080), Fps::new(30_000, 1001));
        assert_eq!(header.len(), 32);
        assert_eq!(&header[0..4], b"DKIF");
        assert_eq!(u16::from_le_bytes([header[4], header[5]]), 0);
        assert_eq!(u16::from_le_bytes([header[6], header[7]]), 32);
        assert_eq!(&header[8..12], b"AV01");
        assert_eq!(u16::from_le_bytes([header[12], header[13]]), 1920);
        assert_eq!(u16::from_le_bytes([header[14], header[15]]), 1080);
        assert_eq!(u32::from_le_bytes([header[16], header[17], header[18], header[19]]), 30_000);
        assert_eq!(u32::from_le_bytes([header[20], header[21], header[22], header[23]]), 1001);
        assert_eq!(u32::from_le_bytes([header[24], header[25], header[26], header[27]]), 0);
        assert_eq!(u32::from_le_bytes([header[28], header[29], header[30], header[31]]), 0);

        let frame_hdr = ivf_frame_header(0x0001_2345, 0x0102_0304_0506_0708);
        assert_eq!(frame_hdr.len(), 12);
        assert_eq!(u32::from_le_bytes([frame_hdr[0], frame_hdr[1], frame_hdr[2], frame_hdr[3]]), 0x0001_2345);
        assert_eq!(
            u64::from_le_bytes([
                frame_hdr[4],
                frame_hdr[5],
                frame_hdr[6],
                frame_hdr[7],
                frame_hdr[8],
                frame_hdr[9],
                frame_hdr[10],
                frame_hdr[11],
            ]),
            0x0102_0304_0506_0708
        );
    }

    #[test]
    fn mpeg2_crc32_and_pat_pmt_tables_match_spec() {
        assert_eq!(mpeg2_crc32(b"123456789"), 0x0376_e6e7);
        assert!(MpegTsWriter::new(Codec::Av1, Fps::new(30, 1), 4).is_none());

        for (codec, expected_stream_type) in [(Codec::H264, 0x1bu8), (Codec::Hevc, 0x24u8)] {
            let mut writer = MpegTsWriter::new(codec, Fps::new(30, 1), 4).unwrap();
            let data = writer.packetize_frame(&[0x00, 0x00, 0x00, 0x01, 0x65], 0);
            assert_eq!(data.len(), TS_PACKET_SIZE * 3);

            let pat = &data[0..TS_PACKET_SIZE];
            assert_eq!(&pat[0..5], &[0x47, 0x40, 0x00, 0x10, 0x00]);
            assert_eq!(pat[5], 0x00);
            assert_eq!(&pat[6..8], &[0xb0, 0x0d]);
            assert_eq!(&pat[13..17], &[0x00, 0x01, 0xf0, 0x00]);
            assert_eq!(mpeg2_crc32(&pat[5..21]), 0);
            assert!(pat[21..TS_PACKET_SIZE].iter().all(|&b| b == 0xff));

            let pmt = &data[TS_PACKET_SIZE..TS_PACKET_SIZE * 2];
            assert_eq!(&pmt[0..5], &[0x47, 0x50, 0x00, 0x10, 0x00]);
            assert_eq!(pmt[5], 0x02);
            assert_eq!(&pmt[6..8], &[0xb0, 0x12]);
            assert_eq!(&pmt[13..15], &[0xe1, 0x00]);
            assert_eq!(pmt[17], expected_stream_type);
            assert_eq!(&pmt[18..20], &[0xe1, 0x00]);
            assert_eq!(mpeg2_crc32(&pmt[5..26]), 0);
            assert!(pmt[26..TS_PACKET_SIZE].iter().all(|&b| b == 0xff));

            let second = writer.packetize_frame(&[0x00, 0x00, 0x00, 0x01, 0x41], 1);
            assert_eq!(second.len(), TS_PACKET_SIZE);
        }
    }

    #[test]
    fn mpegts_pes_timestamps_and_bframe_reorder_order() {
        let decode_ts = |b: &[u8], expected_prefix: u8| -> u64 {
            assert_eq!(b[0] & 0xf0, expected_prefix);
            assert_eq!(b[0] & 0x01, 1);
            assert_eq!(b[2] & 0x01, 1);
            assert_eq!(b[4] & 0x01, 1);
            ((u64::from(b[0] >> 1) & 0x07) << 30)
                | (u64::from(b[1]) << 22)
                | (u64::from(b[2] >> 1) << 15)
                | (u64::from(b[3]) << 7)
                | u64::from(b[4] >> 1)
        };

        for ts in [0u64, 1, 90_000, 102_000, 0x1_0000_0000, 0x1_ffff_ffff] {
            assert_eq!(decode_ts(&encode_pes_timestamp(0x30, ts), 0x30), ts);
            assert_eq!(decode_ts(&encode_pes_timestamp(0x10, ts), 0x10), ts);
        }

        assert_eq!(frame_to_90khz(1, Fps::new(30, 1)), 3_000);
        assert_eq!(frame_to_90khz(1753, Fps::new(30, 1)), 5_259_000);
        assert_eq!(frame_to_90khz(1, Fps::new(30_000, 1001)), 3_003);
        assert_eq!(frame_to_90khz(1000, Fps::new(30_000, 1001)), 3_003_000);

        let mut writer = MpegTsWriter::new(Codec::H264, Fps::new(30, 1), 4).unwrap();
        let decode_order_output_ts = [0u64, 5, 3, 1, 2, 4];
        let mut decoded_pairs = Vec::new();
        for (i, &out_ts) in decode_order_output_ts.iter().enumerate() {
            let chunk = writer.packetize_frame(&[0x00, 0x00, 0x00, 0x01, 0x41], out_ts);
            let video_pkt =
                if i == 0 { &chunk[TS_PACKET_SIZE * 2..TS_PACKET_SIZE * 3] } else { &chunk[0..TS_PACKET_SIZE] };
            let af_len = usize::from(video_pkt[4]);
            let pes = &video_pkt[5 + af_len..];
            assert_eq!(&pes[0..9], &[0x00, 0x00, 0x01, 0xe0, 0x00, 0x00, 0x80, 0xc0, 0x0a]);
            let pts = decode_ts(&pes[9..14], 0x30);
            let dts = decode_ts(&pes[14..19], 0x10);
            assert!(pts >= dts);
            decoded_pairs.push((pts, dts));
        }

        let dts_list: Vec<u64> = decoded_pairs.iter().map(|&(_, dts)| dts).collect();
        let pts_list: Vec<u64> = decoded_pairs.iter().map(|&(pts, _)| pts).collect();
        assert_eq!(dts_list, vec![90_000, 93_000, 96_000, 99_000, 102_000, 105_000]);
        assert_eq!(pts_list, vec![102_000, 117_000, 111_000, 105_000, 108_000, 114_000]);
        let mut sorted_pts = pts_list;
        sorted_pts.sort_unstable();
        assert_eq!(sorted_pts, vec![102_000, 105_000, 108_000, 111_000, 114_000, 117_000]);

        let mut clamp_writer = MpegTsWriter::new(Codec::Hevc, Fps::new(30, 1), 0).unwrap();
        let _ = clamp_writer.packetize_frame(&[1], 0);
        let clamped = clamp_writer.packetize_frame(&[2], 0);
        let af_len = usize::from(clamped[4]);
        let pes = &clamped[5 + af_len..];
        assert_eq!(decode_ts(&pes[9..14], 0x30), decode_ts(&pes[14..19], 0x10));
    }

    #[test]
    fn mpegts_packetization_handles_rem_183_184_and_multi_packet_payloads() {
        let mut writer = MpegTsWriter::new(Codec::H264, Fps::new(30, 1), 0).unwrap();
        let mut expected_cc = 0u8;
        let test_lengths = [164usize, 165, 163, 1, 500, 3500];

        for (frame_idx, &len) in test_lengths.iter().enumerate() {
            let payload: Vec<u8> = (0..len).map(|i| ((i * 31 + frame_idx * 7) & 0xff) as u8).collect();
            let raw = writer.packetize_frame(&payload, frame_idx as u64);
            assert_eq!(raw.len() % TS_PACKET_SIZE, 0);

            let video_bytes = if frame_idx == 0 { &raw[TS_PACKET_SIZE * 2..] } else { raw };
            let packet_count = video_bytes.len() / TS_PACKET_SIZE;
            if len == 164 {
                assert_eq!(packet_count, 1);
                assert_eq!(video_bytes[3] & 0x30, 0x30);
                assert_eq!(video_bytes[4], 0);
            } else if len == 165 {
                assert_eq!(packet_count, 1);
                assert_eq!(video_bytes[3] & 0x30, 0x10);
            } else if len == 163 {
                assert_eq!(packet_count, 1);
                assert_eq!(video_bytes[3] & 0x30, 0x30);
                assert_eq!(video_bytes[4], 1);
                assert_eq!(video_bytes[5], 0x00);
            }

            let mut reassembled = Vec::new();
            let (packets, rem) = video_bytes.as_chunks::<TS_PACKET_SIZE>();
            assert!(rem.is_empty());
            for (pkt_idx, pkt) in packets.iter().enumerate() {
                assert_eq!(pkt[0], TS_SYNC_BYTE);
                assert_eq!(pkt[1], if pkt_idx == 0 { 0x41 } else { 0x01 });
                assert_eq!(pkt[2], 0x00);
                assert_eq!(pkt[3] & 0x0f, expected_cc);
                expected_cc = (expected_cc + 1) & 0x0f;

                let afc = (pkt[3] >> 4) & 0x03;
                match afc {
                    0b01 => reassembled.extend_from_slice(&pkt[4..TS_PACKET_SIZE]),
                    0b11 => {
                        let af_len = usize::from(pkt[4]);
                        if af_len >= 1 {
                            assert_eq!(pkt[5], 0x00);
                            assert!(pkt[6..5 + af_len].iter().all(|&b| b == 0xff));
                        }
                        reassembled.extend_from_slice(&pkt[5 + af_len..TS_PACKET_SIZE]);
                    }
                    other => panic!("unexpected adaptation_field_control {other}"),
                }
            }
            assert_eq!(reassembled.len(), 19 + len);
            assert_eq!(&reassembled[19..], payload.as_slice());
        }
    }

    #[test]
    fn muxer_arguments_cover_h264_hevc_av1_and_faststart() {
        let to_strings = |args: Vec<OsString>| -> Vec<String> {
            args.into_iter().map(|s| s.to_string_lossy().into_owned()).collect()
        };

        let h264 = test_config("out.mp4", Codec::H264, 30);
        assert_eq!(
            to_strings(muxer_arguments(&h264).unwrap()),
            vec![
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "mpegts",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "copy",
                "-movflags",
                "+faststart",
                "out.mp4",
            ]
        );

        let mut hevc = test_config("out.mp4", Codec::Hevc, 30);
        hevc.faststart = false;
        assert_eq!(
            to_strings(muxer_arguments(&hevc).unwrap()),
            vec![
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "mpegts",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "copy",
                "-tag:v",
                "hvc1",
                "out.mp4",
            ]
        );

        let av1 = test_config("out.mkv", Codec::Av1, 30);
        assert_eq!(
            to_strings(muxer_arguments(&av1).unwrap()),
            vec![
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "ivf",
                "-r",
                "30/1",
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                "copy",
                "out.mkv",
            ]
        );
    }

    #[test]
    fn config_support_filters_incompatible_options() {
        let valid = test_config("out.mp4", Codec::H264, 30);
        assert!(nvenc_direct_supports_config(&valid));

        let mut with_audio = valid.clone();
        with_audio.audio.push(crate::AudioInput::new("a.wav"));
        assert!(!nvenc_direct_supports_config(&with_audio));

        let mut software = valid.clone();
        software.hardware = Hardware::Software;
        assert!(!nvenc_direct_supports_config(&software));

        let mut native = valid.clone();
        native.backend = Backend::Native;
        assert!(!nvenc_direct_supports_config(&native));

        let mut ten_bit = test_config("out.mp4", Codec::Hevc, 30);
        ten_bit.pix_fmt = Some(PixelFormat::Yuv420p10le);
        assert!(!nvenc_direct_supports_config(&ten_bit));

        let mut film_tune = valid.clone();
        film_tune.tune = Some(Tune::Film);
        assert!(!nvenc_direct_supports_config(&film_tune));

        let mut too_small = valid.clone();
        too_small.size = FrameSize::new(64, 64);
        assert!(!nvenc_direct_supports_config(&too_small));

        let mut auto_lossless = valid.clone();
        auto_lossless.crf = Some(0);
        assert!(!nvenc_direct_supports_config(&auto_lossless));

        assert!(codec_guid_for(Codec::Vp9).is_err());
        assert!(profile_guid_for(Codec::Vp9).is_err());
        assert!(muxer_arguments(&test_config("out.webm", Codec::Vp9, 30)).is_err());
    }

    #[test]
    fn nv12_and_yuv420p_packing_round_trip_with_pitch_padding() {
        let size = FrameSize::new(4, 2);
        let pitch = 8;
        let nv12 = vec![10, 11, 12, 13, 20, 21, 22, 23, 100, 200, 110, 210];
        let mut pitched = Vec::new();
        pack_nv12_pitched(&nv12, size, pitch, &mut pitched);
        assert_eq!(pitched.len(), 24);
        assert_eq!(unpack_nv12_pitched(&pitched, size, pitch), nv12);

        let yuv420p = vec![10, 11, 12, 13, 20, 21, 22, 23, 100, 110, 200, 210];
        let mut pitched_from_420p = Vec::new();
        pack_yuv420p_to_nv12_pitched(&yuv420p, size, pitch, &mut pitched_from_420p);
        assert_eq!(unpack_nv12_pitched(&pitched_from_420p, size, pitch), nv12);
    }

    #[test]
    fn sync_drain_tracker_drains_mini_gop_batches_without_leaking_slots() {
        let mut hq = SyncDrainTracker::default();
        let mut in_flight = 0usize;
        for _ in 0..27 {
            in_flight += 1;
            hq.on_need_more_input();
        }
        in_flight += 1;
        let drained = hq.on_success();
        assert_eq!(drained, 1);
        in_flight -= drained;
        assert_eq!(in_flight, 27);

        for _ in 0..10 {
            for _ in 0..4 {
                in_flight += 1;
                hq.on_need_more_input();
            }
            in_flight += 1;
            let drained = hq.on_success();
            assert_eq!(drained, 5);
            in_flight -= drained;
            assert_eq!(in_flight, 27);
        }

        let mut low_latency = SyncDrainTracker::default();
        for _ in 0..5 {
            assert_eq!(low_latency.on_success(), 1);
        }
    }

    #[test]
    fn pool_checkout_return_gpu_wait_and_abort_wake_waiters() {
        let owners: Vec<Arc<dyn Any + Send + Sync>> =
            (0..2usize).map(|i| Arc::new(i) as Arc<dyn Any + Send + Sync>).collect();
        let pool = NvencPixelPool::from_mock_owners(FrameSize::new(320, 240), 512, owners);
        assert_eq!(pool.size(), FrameSize::new(320, 240));
        assert_eq!(pool.pitch(), 512);
        assert_eq!(pool.capacity(), 2);

        let first = pool.checkout().unwrap();
        let second = pool.checkout().unwrap();
        assert_eq!(*first.owner().downcast_ref::<usize>().unwrap(), 0);
        assert_eq!(*second.owner().downcast_ref::<usize>().unwrap(), 1);
        assert_eq!(first.size(), FrameSize::new(320, 240));
        assert_eq!(first.pitch(), 512);
        assert_ne!(first.slot_and_pool().0, second.slot_and_pool().0);
        assert_eq!(first.slot_and_pool().1, second.slot_and_pool().1);
        assert!(pool.try_checkout().unwrap().is_none());

        let wait_calls = Arc::new(AtomicUsize::new(0));
        let wait_calls_clone = wait_calls.clone();
        first.set_gpu_wait(move || {
            wait_calls_clone.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        first.wait_gpu().unwrap();
        first.wait_gpu().unwrap();
        assert_eq!(wait_calls.load(Ordering::SeqCst), 1);

        second.set_gpu_wait(|| Err("gpu boom".to_owned()));
        assert_eq!(second.wait_gpu().unwrap_err(), "gpu boom");
        assert_eq!(second.wait_gpu().unwrap_err(), "gpu boom");

        let pool_for_waiter = pool.clone();
        let acquired = Arc::new(AtomicBool::new(false));
        let acquired_clone = acquired.clone();
        let waiter = thread::spawn(move || {
            let slot = pool_for_waiter.checkout().unwrap();
            acquired_clone.store(true, Ordering::Release);
            slot.slot_and_pool().0
        });
        thread::sleep(Duration::from_millis(20));
        assert!(!acquired.load(Ordering::Acquire));
        drop(first);
        let reused_id = waiter.join().unwrap();
        assert_eq!(reused_id, 0);

        let second_hold = pool.checkout().unwrap();
        let pool_for_abort = pool.clone();
        let abort_waiter = thread::spawn(move || pool_for_abort.checkout());
        thread::sleep(Duration::from_millis(20));
        pool.abort("cancelled");
        let err = abort_waiter.join().unwrap().err().expect("aborted checkout must fail");
        assert_eq!(err.code(), crate::code::WRITER);
        assert!(err.to_string().contains("cancelled"));
        assert!(pool.try_checkout().is_err());
        drop(second_hold);
        drop(second);
    }
}
