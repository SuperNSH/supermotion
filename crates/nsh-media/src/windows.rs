#[cfg(target_os = "windows")]
use std::{
    ffi::c_void,
    iter::once,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
use windows::{
    Win32::{
        Foundation::HMODULE,
        Media::MediaFoundation::{
            CODECAPI_AVEncCommonQuality, CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
            CODECAPI_AVEncMPVDefaultBPictureCount, ICodecAPI, IMFActivate, IMFAttributes, IMFDXGIDeviceManager,
            IMFMediaBuffer, IMFMediaType, IMFSample, IMFSinkWriter, MF_LOW_LATENCY,
            MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, MF_MT_AAC_PAYLOAD_TYPE, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
            MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
            MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
            MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_ALL_STREAMS, MF_SINK_WRITER_D3D_MANAGER,
            MF_SINK_WRITER_DISABLE_THROTTLING, MF_SINK_WRITER_STATISTICS, MF_VERSION, MFAudioFormat_AAC,
            MFAudioFormat_PCM, MFCreateDXGISurfaceBuffer, MFMediaType_Audio, MFMediaType_Video, MFNominalRange_16_235,
            MFSTARTUP_FULL, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, MFT_FRIENDLY_NAME_Attribute,
            MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
            MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
            eAVEncCommonRateControlMode_Quality,
        },
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_UI4},
        },
    },
    core::{GUID, HRESULT, IUnknown, Interface, PCSTR, PCWSTR, PWSTR},
};

use crate::{Codec, EncoderConfig, Fps, FrameSize, Hardware, MediaError};
#[cfg(target_os = "windows")]
use crate::{
    Container, EncodeSummary, Frame, USER_LOG_TARGET, colour_tags,
    mix::{MIX_RATE, Mixer, to_i16},
    yuv,
};

#[cfg(target_os = "windows")]
const AAC_BYTES_PER_SECOND: u32 = 24_000;
#[cfg(target_os = "windows")]
const AAC_PROFILE_LEVEL: u32 = 0x29;
#[cfg(target_os = "windows")]
const H264_PROFILE_HIGH: u32 = 100;
#[cfg(any(target_os = "windows", test))]
const CODEC_NOT_FOUND: i32 = 0xC00D_5212_u32 as i32;
#[cfg(any(target_os = "windows", test))]
const INVALID_MEDIA_TYPE: i32 = 0xC00D_36B4_u32 as i32;
const ENUM_SOFTWARE: u32 = 0x1 | 0x40;
const ENUM_HARDWARE: u32 = 0x4 | 0x40;
const ENUM_ALL: u32 = 0x3F;
#[cfg(target_os = "windows")]
const STOP_LIMIT: Duration = Duration::from_secs(3);
#[cfg(target_os = "windows")]
const AUDIO_STALL_LIMIT: Duration = Duration::from_secs(30);
#[cfg(target_os = "windows")]
const POLL: Duration = Duration::from_millis(10);
#[cfg(target_os = "windows")]
const IDLE_POLL: Duration = Duration::from_millis(50);
#[cfg(target_os = "windows")]
const BACKPRESSURE_POLL: Duration = Duration::from_millis(1);
#[cfg(target_os = "windows")]
const MAX_QUEUED_SAMPLES: u64 = 12;
#[cfg(target_os = "windows")]
const MAX_QUEUED_BYTES: u32 = 64 * 1024 * 1024;
const NV12_STRIDE_ALIGN: usize = 64;
#[cfg(target_os = "windows")]
const MF_64_BYTE_ALIGNMENT: u32 = 63;
#[cfg(target_os = "windows")]
const QUALITY_VS_SPEED_DEFAULT: u32 = 33;
#[cfg(target_os = "windows")]
const QUALITY_VS_SPEED_DRAFT: u32 = 0;
#[cfg(target_os = "windows")]
const MIX_RATE_WINDOWS: u32 = MIX_RATE;
#[cfg(not(target_os = "windows"))]
#[cfg_attr(not(test), allow(dead_code))]
const MIX_RATE_WINDOWS: u32 = 48_000;

#[cfg(target_os = "windows")]
const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
#[cfg(target_os = "windows")]
const D3D11_SDK_VERSION: u32 = 7;
#[cfg(target_os = "windows")]
const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;
#[cfg(target_os = "windows")]
const D3D11_CREATE_DEVICE_VIDEO_SUPPORT: u32 = 0x800;
#[cfg(any(target_os = "windows", test))]
const DXGI_FORMAT_NV12: u32 = 103;
#[cfg(any(target_os = "windows", test))]
const D3D11_USAGE_DEFAULT: u32 = 0;
#[cfg(any(target_os = "windows", test))]
const D3D11_USAGE_STAGING: u32 = 3;
#[cfg(any(target_os = "windows", test))]
const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
#[cfg(any(target_os = "windows", test))]
const D3D11_CPU_ACCESS_WRITE: u32 = 0x10000;
#[cfg(target_os = "windows")]
const D3D11_MAP_WRITE: u32 = 2;
#[cfg(target_os = "windows")]
const IID_ID3D10_MULTITHREAD: GUID = GUID::from_u128(0x9b7e4e00_342c_4106_a19f_4f2704f689f0);
#[cfg(target_os = "windows")]
const IID_ID3D11_TEXTURE2D: GUID = GUID::from_u128(0x6f15aaf2_d208_4e89_9ab4_489535d34f9c);

#[cfg(any(target_os = "windows", test))]
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct D3d11Texture2dDesc {
    width: u32,
    height: u32,
    mip_levels: u32,
    array_size: u32,
    format: u32,
    sample_count: u32,
    sample_quality: u32,
    usage: u32,
    bind_flags: u32,
    cpu_access_flags: u32,
    misc_flags: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct D3d11MappedSubresource {
    data: *mut c_void,
    row_pitch: u32,
    _depth_pitch: u32,
}

#[cfg(any(target_os = "windows", test))]
fn nv12_staging_desc(width: u32, height: u32) -> D3d11Texture2dDesc {
    D3d11Texture2dDesc {
        width,
        height,
        mip_levels: 1,
        array_size: 1,
        format: DXGI_FORMAT_NV12,
        sample_count: 1,
        sample_quality: 0,
        usage: D3D11_USAGE_STAGING,
        bind_flags: 0,
        cpu_access_flags: D3D11_CPU_ACCESS_WRITE,
        misc_flags: 0,
    }
}

#[cfg(any(target_os = "windows", test))]
fn nv12_gpu_desc(width: u32, height: u32, bind_flags: u32) -> D3d11Texture2dDesc {
    D3d11Texture2dDesc {
        width,
        height,
        mip_levels: 1,
        array_size: 1,
        format: DXGI_FORMAT_NV12,
        sample_count: 1,
        sample_quality: 0,
        usage: D3D11_USAGE_DEFAULT,
        bind_flags,
        cpu_access_flags: 0,
        misc_flags: 0,
    }
}

#[cfg(any(target_os = "windows", test))]
fn copy_nv12_rows(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: usize,
    height: usize,
) -> bool {
    if !height.is_multiple_of(2) || src_stride < width || dst_stride < width {
        return false;
    }
    let total_rows = height + height / 2;
    let Some(src_need) = src_stride.checked_mul(total_rows) else {
        return false;
    };
    let Some(dst_need) = dst_stride.checked_mul(total_rows) else {
        return false;
    };
    if src.len() < src_need || dst.len() < dst_need {
        return false;
    }
    if src_stride == dst_stride {
        dst[..src_need].copy_from_slice(&src[..src_need]);
        return true;
    }
    for row in 0..total_rows {
        let s = row * src_stride;
        let d = row * dst_stride;
        dst[d..d + width].copy_from_slice(&src[s..s + width]);
    }
    true
}

pub(crate) fn check_windows_hardware(hardware: Hardware) -> Result<(), MediaError> {
    match hardware {
        Hardware::VideoToolbox => Err(MediaError::invalid_config("VideoToolbox is only available on macOS")),
        Hardware::Vaapi => Err(MediaError::invalid_config("VAAPI is only available on Linux")),
        Hardware::Auto | Hardware::Software | Hardware::Nvenc | Hardware::Qsv | Hardware::Amf => Ok(()),
    }
}

pub(crate) fn hardware_enum_flags(hardware: Hardware) -> u32 {
    match hardware {
        Hardware::Software => ENUM_SOFTWARE,
        Hardware::Nvenc | Hardware::Qsv | Hardware::Amf => ENUM_HARDWARE,
        Hardware::Auto | Hardware::VideoToolbox | Hardware::Vaapi => ENUM_ALL,
    }
}

pub(crate) fn requires_hardware_mft(hardware: Hardware) -> bool {
    matches!(hardware, Hardware::Nvenc | Hardware::Qsv | Hardware::Amf)
}

pub(crate) fn vendor_matches_hardware(hardware: Hardware, friendly_name: &str) -> bool {
    let lower = friendly_name.to_ascii_lowercase();
    match hardware {
        Hardware::Nvenc => lower.contains("nvidia") || lower.contains("nvenc"),
        Hardware::Qsv => lower.contains("intel") || lower.contains("quick sync") || lower.contains("qsv"),
        Hardware::Amf => lower.contains("amd") || lower.contains("radeon") || lower.contains("amf"),
        Hardware::Auto | Hardware::Software | Hardware::VideoToolbox | Hardware::Vaapi => true,
    }
}

#[cfg(target_os = "windows")]
pub struct WindowsEncoder {
    config: EncoderConfig,
    mixer: Option<Mixer>,
    stop: Arc<AtomicBool>,
    audio_error: Arc<Mutex<Option<MediaError>>>,
    sink: Option<Sink>,
    frames_written: u64,
    finished: bool,
}

#[cfg(target_os = "windows")]
// SAFETY: `new` creates no COM object; the sink is created on the writer thread and the flags are plain Rust values.
unsafe impl Send for WindowsEncoder {}

#[cfg(target_os = "windows")]
impl WindowsEncoder {
    pub(crate) fn new(config: EncoderConfig) -> Result<Self, MediaError> {
        config.validate()?;
        check_windows_hardware(config.hardware)?;
        if !matches!(config.codec, Codec::H264 | Codec::Hevc) {
            return Err(MediaError::invalid_config(format!(
                "{} is not supported by Media Foundation; use --encoder ffmpeg",
                config.codec
            )));
        }
        if config.container()? != Container::Mp4 {
            return Err(MediaError::invalid_config(
                "Media Foundation writes .mp4 only; use an .mp4 output or --encoder ffmpeg",
            ));
        }
        if config.pix_fmt.is_some_and(|format| format != config.codec.default_pix_fmt()) {
            return Err(MediaError::invalid_config(format!(
                "the native encoder chooses the pixel format for {}; leave pix_fmt unset",
                config.codec
            )));
        }
        let mixer = if config.audio.is_empty() {
            None
        } else {
            Some(Mixer::open(&config.audio, config.duration_s(), config.loudness.as_ref())?)
        };
        if !encoder_installed(config.codec, config.hardware)? {
            let detail = match config.hardware {
                Hardware::Nvenc => "NVIDIA NVENC Media Foundation",
                Hardware::Qsv => "Intel QSV Media Foundation",
                Hardware::Amf => "AMD AMF Media Foundation",
                _ => "Media Foundation",
            };
            return Err(MediaError::invalid_config(format!(
                "no {} {detail} encoder is installed on this Windows; use --encoder ffmpeg or --hardware software",
                codec_label(config.codec)
            )));
        }
        Ok(Self {
            config,
            mixer,
            stop: Arc::new(AtomicBool::new(false)),
            audio_error: Arc::new(Mutex::new(None)),
            sink: None,
            frames_written: 0,
            finished: false,
        })
    }

    pub(crate) fn config(&self) -> &EncoderConfig {
        &self.config
    }

    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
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
        if self.stop.load(Ordering::Acquire) {
            return Err(self.stopped());
        }
        if self.sink.is_none() {
            let mixer = self.mixer.take();
            self.sink = Some(Sink::open(&self.config, mixer, Arc::clone(&self.stop), Arc::clone(&self.audio_error))?);
        }
        let Some(sink) = self.sink.as_mut() else {
            return Err(MediaError::writer("the sink is missing"));
        };
        if let Err(error) = sink.write_video(self.frames_written, frame, self.config.fps) {
            return Err(if self.stop.load(Ordering::Acquire) { self.stopped() } else { error });
        }
        self.frames_written += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<EncodeSummary, MediaError> {
        self.finished = true;
        if self.frames_written != self.config.frames {
            return Err(MediaError::writer(format!(
                "the encoder received {} of {} frames",
                self.frames_written, self.config.frames
            )));
        }
        let Some(sink) = self.sink.take() else {
            return Err(MediaError::writer("the encoder received no frames"));
        };
        sink.finish()?;
        colour_tags::tag_bt709(&self.config.output)
            .map_err(|error| MediaError::io(format!("tagging {}", self.config.output.display()), error))?;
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

    fn stopped(&self) -> MediaError {
        lock(&self.audio_error).take().unwrap_or_else(|| MediaError::writer("the encode was cancelled"))
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsEncoder {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.stop.store(true, Ordering::Release);
        if let Some(sink) = self.sink.take() {
            sink.abandon();
        }
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct SharedWriter(IMFSinkWriter);

#[cfg(target_os = "windows")]
// SAFETY: the sink writer is MTA and each thread accesses a different stream.
unsafe impl Send for SharedWriter {}

#[cfg(target_os = "windows")]
struct StagingTexture {
    width: u32,
    height: u32,
    texture: IUnknown,
}

#[cfg(target_os = "windows")]
struct DxgiDevice {
    device: IUnknown,
    context: IUnknown,
    manager: IMFDXGIDeviceManager,
    staging: Option<StagingTexture>,
}

#[cfg(target_os = "windows")]
impl DxgiDevice {
    fn open(api: &Api) -> Result<Self, String> {
        let create_d3d11 = api.d3d11_create_device.as_ref().map_err(Clone::clone)?;
        let create_mgr = api.create_dxgi_manager.as_ref().map_err(Clone::clone)?;
        let mut raw_device: *mut c_void = ptr::null_mut();
        let mut raw_context: *mut c_void = ptr::null_mut();
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        // SAFETY: `raw_device` and `raw_context` receive owned COM pointers; null adapter picks the default hardware GPU.
        let hr = unsafe {
            create_d3d11(
                ptr::null_mut(),
                D3D_DRIVER_TYPE_HARDWARE,
                ptr::null_mut(),
                flags,
                ptr::null(),
                0,
                D3D11_SDK_VERSION,
                &mut raw_device,
                ptr::null_mut(),
                &mut raw_context,
            )
        };
        if hr.is_err() || raw_device.is_null() || raw_context.is_null() {
            if !raw_device.is_null() {
                // SAFETY: releases the partial COM pointer if context creation failed.
                drop(unsafe { IUnknown::from_raw(raw_device) });
            }
            if !raw_context.is_null() {
                // SAFETY: releases the partial COM pointer if device creation failed.
                drop(unsafe { IUnknown::from_raw(raw_context) });
            }
            return Err(format!("D3D11CreateDevice failed (HRESULT 0x{:08X})", hr.0 as u32));
        }
        // SAFETY: D3D11CreateDevice succeeded and returned owned ID3D11Device and ID3D11DeviceContext pointers.
        let device = unsafe { IUnknown::from_raw(raw_device) };
        let context = unsafe { IUnknown::from_raw(raw_context) };
        enable_d3d11_multithread(&device);

        let mut reset_token = 0u32;
        let mut raw_mgr: *mut c_void = ptr::null_mut();
        // SAFETY: `reset_token` and `raw_mgr` are valid stack out-pointers.
        let mgr_hr = unsafe { create_mgr(&mut reset_token, &mut raw_mgr) };
        if mgr_hr.is_err() || raw_mgr.is_null() {
            return Err(format!("MFCreateDXGIDeviceManager failed (HRESULT 0x{:08X})", mgr_hr.0 as u32));
        }
        // SAFETY: MFCreateDXGIDeviceManager succeeded and returned an owned IMFDXGIDeviceManager reference.
        let manager = unsafe { IMFDXGIDeviceManager::from_raw(raw_mgr) };
        // SAFETY: `device` is an active ID3D11Device and `reset_token` came from MFCreateDXGIDeviceManager.
        unsafe { manager.ResetDevice(&device, reset_token) }
            .map_err(|err| format!("IMFDXGIDeviceManager::ResetDevice failed ({err})"))?;
        Ok(Self { device, context, manager, staging: None })
    }

    fn create_texture_2d(&self, desc: &D3d11Texture2dDesc) -> Option<IUnknown> {
        let raw_device = self.device.as_raw();
        // SAFETY: ID3D11Device vtable slot 5 is CreateTexture2D(This, pDesc, pInitialData, ppTexture2D).
        let create_tex2d: unsafe extern "system" fn(
            *mut c_void,
            *const D3d11Texture2dDesc,
            *const c_void,
            *mut *mut c_void,
        ) -> HRESULT = unsafe {
            let vtable = *(raw_device as *const *const *const c_void);
            std::mem::transmute(*vtable.add(5))
        };
        let mut raw_tex: *mut c_void = ptr::null_mut();
        // why: D3D11 forbids non-null pInitialData on DXGI_FORMAT_NV12 textures, so upload goes through a staging texture.
        // SAFETY: `desc` is valid and `pInitialData` is null.
        let hr = unsafe { create_tex2d(raw_device, desc, ptr::null(), &mut raw_tex) };
        if hr.is_err() || raw_tex.is_null() {
            return None;
        }
        // SAFETY: CreateTexture2D succeeded and returned an owned ID3D11Texture2D COM pointer.
        Some(unsafe { IUnknown::from_raw(raw_tex) })
    }

    fn staging_texture(&mut self, width: u32, height: u32) -> Option<&IUnknown> {
        if self.staging.as_ref().is_none_or(|s| s.width != width || s.height != height) {
            let desc = nv12_staging_desc(width, height);
            let texture = self.create_texture_2d(&desc)?;
            self.staging = Some(StagingTexture { width, height, texture });
        }
        self.staging.as_ref().map(|s| &s.texture)
    }

    fn upload_staging(&mut self, bytes: &[u8], width: u32, height: u32, stride: usize) -> bool {
        let Some(staging_raw) = self.staging_texture(width, height).map(IUnknown::as_raw) else {
            return false;
        };
        let raw_ctx = self.context.as_raw();
        // SAFETY: ID3D11DeviceContext vtable slots 14 and 15 are Map and Unmap.
        let (map_fn, unmap_fn) = unsafe {
            let vtable = *(raw_ctx as *const *const *const c_void);
            (
                std::mem::transmute::<
                    *const c_void,
                    unsafe extern "system" fn(
                        *mut c_void,
                        *mut c_void,
                        u32,
                        u32,
                        u32,
                        *mut D3d11MappedSubresource,
                    ) -> HRESULT,
                >(*vtable.add(14)),
                std::mem::transmute::<*const c_void, unsafe extern "system" fn(*mut c_void, *mut c_void, u32)>(
                    *vtable.add(15),
                ),
            )
        };
        let mut mapped = D3d11MappedSubresource { data: ptr::null_mut(), row_pitch: 0, _depth_pitch: 0 };
        // SAFETY: `staging_raw` is a live D3D11_USAGE_STAGING texture with D3D11_CPU_ACCESS_WRITE.
        let hr = unsafe { map_fn(raw_ctx, staging_raw, 0, D3D11_MAP_WRITE, 0, &mut mapped) };
        if hr.is_err() || mapped.data.is_null() {
            return false;
        }
        let dst_stride = mapped.row_pitch as usize;
        let total_rows = height as usize + (height as usize) / 2;
        let copied = dst_stride.checked_mul(total_rows).is_some_and(|dst_len| {
            // SAFETY: Map succeeded on an NV12 texture of `height` luma rows + `height / 2` chroma rows at `row_pitch` stride.
            let dst = unsafe { std::slice::from_raw_parts_mut(mapped.data.cast::<u8>(), dst_len) };
            copy_nv12_rows(bytes, stride, dst, dst_stride, width as usize, height as usize)
        });
        // SAFETY: balances the successful Map call on `staging_raw`.
        unsafe { unmap_fn(raw_ctx, staging_raw, 0) };
        copied
    }

    fn copy_resource(&self, dst: &IUnknown, src: &IUnknown) {
        let raw_ctx = self.context.as_raw();
        // SAFETY: ID3D11DeviceContext vtable slot 47 is CopyResource(This, pDstResource, pSrcResource).
        unsafe {
            let vtable = *(raw_ctx as *const *const *const c_void);
            let copy_fn: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(*vtable.add(47));
            copy_fn(raw_ctx, dst.as_raw(), src.as_raw());
        }
    }

    fn create_nv12_sample(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        time: i64,
        duration: i64,
    ) -> Option<IMFSample> {
        let tex = self
            .create_texture_2d(&nv12_gpu_desc(width, height, D3D11_BIND_SHADER_RESOURCE))
            .or_else(|| self.create_texture_2d(&nv12_gpu_desc(width, height, 0)))?;
        if !self.upload_staging(bytes, width, height, stride) {
            return None;
        }
        let staging = &self.staging.as_ref()?.texture;
        self.copy_resource(&tex, staging);
        // SAFETY: `tex` implements ID3D11Texture2D (`IID_ID3D11_TEXTURE2D`) and stays live until buffer drops.
        let buffer = unsafe { MFCreateDXGISurfaceBuffer(&IID_ID3D11_TEXTURE2D, &tex, 0, false) }.ok()?;
        // SAFETY: `buffer` is a live IMFMediaBuffer wrapping `tex`; `GetMaxLength` returns the DXGI surface's byte length.
        let max_len = unsafe { buffer.GetMaxLength() }.ok()?;
        // SAFETY: `max_len` is within the buffer's maximum capacity.
        unsafe { buffer.SetCurrentLength(max_len) }.ok()?;
        let api = api().ok()?;
        let mut sample_raw: *mut c_void = ptr::null_mut();
        // SAFETY: `sample_raw` is a valid out pointer.
        if unsafe { (api.create_sample)(&mut sample_raw) }.is_err() || sample_raw.is_null() {
            return None;
        }
        // SAFETY: create_sample succeeded and returned an owned IMFSample pointer.
        let sample = unsafe { IMFSample::from_raw(sample_raw) };
        // SAFETY: sample and buffer are live COM objects; times are in 100 ns units.
        unsafe {
            sample.AddBuffer(&buffer).ok()?;
            sample.SetSampleTime(time).ok()?;
            sample.SetSampleDuration(duration).ok()?;
        }
        Some(sample)
    }
}

#[cfg(target_os = "windows")]
fn enable_d3d11_multithread(device: &IUnknown) {
    let mut raw_mt: *mut c_void = ptr::null_mut();
    // SAFETY: queries ID3D10Multithread from a live ID3D11Device.
    if unsafe { device.query(&IID_ID3D10_MULTITHREAD, &mut raw_mt) }.is_ok() && !raw_mt.is_null() {
        // SAFETY: `raw_mt` is an owned ID3D10Multithread reference.
        let mt = unsafe { IUnknown::from_raw(raw_mt) };
        let ptr = mt.as_raw();
        // SAFETY: ID3D10Multithread vtable slot 5 is SetMultithreadProtected(BOOL) -> BOOL.
        unsafe {
            let vtable = *(ptr as *const *const *const c_void);
            let set_mt: unsafe extern "system" fn(*mut c_void, i32) -> i32 = std::mem::transmute(*vtable.add(5));
            let _ = set_mt(ptr, 1);
        }
    }
}

#[cfg(target_os = "windows")]
struct Sink {
    writer: SharedWriter,
    dxgi: Option<DxgiDevice>,
    video_stream: u32,
    audio: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    progress: Arc<AtomicU64>,
    audio_error: Arc<Mutex<Option<MediaError>>>,
    _startup: Startup,
}

#[cfg(target_os = "windows")]
impl Sink {
    fn open(
        config: &EncoderConfig,
        mixer: Option<Mixer>,
        stop: Arc<AtomicBool>,
        audio_error: Arc<Mutex<Option<MediaError>>>,
    ) -> Result<Self, MediaError> {
        let api = api()?;
        remove_reserved(&config.output)?;
        let startup = Startup::new(api)?;
        let dxgi = if config.hardware == Hardware::Software {
            None
        } else {
            match DxgiDevice::open(api) {
                Ok(dxgi) => Some(dxgi),
                Err(reason) => {
                    if requires_hardware_mft(config.hardware) {
                        return Err(MediaError::native(format!(
                            "Media Foundation D3D11/DXGI initialization failed for {}: {reason}",
                            codec_label(config.codec)
                        )));
                    }
                    log::warn!(
                        target: USER_LOG_TARGET,
                        "Windows Media Foundation D3D11/DXGI device unavailable ({reason}); continuing without DXGI device manager"
                    );
                    None
                }
            }
        };
        let attributes = sink_attributes(api, config, dxgi.as_ref())?;
        let url: Vec<u16> = config.output.as_os_str().encode_wide().chain(once(0)).collect();
        let mut raw: *mut c_void = ptr::null_mut();
        // SAFETY: the URL is NUL-terminated and lives for the call; no byte stream is given; the attributes are live.
        check(
            unsafe { (api.create_sink_writer)(PCWSTR(url.as_ptr()), ptr::null_mut(), attributes.as_raw(), &mut raw) },
            "creating the sink writer",
            None,
        )?;
        // SAFETY: a successful call returns an owned reference, which from_raw takes over.
        let writer = SharedWriter(unsafe { IMFSinkWriter::from_raw(raw) });
        let video_stream = add_video_stream(&writer.0, config)?;
        let audio_stream = mixer.as_ref().map(|_| add_audio_stream(&writer.0)).transpose()?;
        // SAFETY: every stream is set up and no sample has been written.
        unsafe { writer.0.BeginWriting() }.map_err(|error| mf_error("starting the writer", &error, None))?;
        let release = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU64::new(0));
        let audio = match (mixer, audio_stream) {
            (Some(mixer), Some(stream)) => {
                let shared = writer.clone();
                let (thread_stop, thread_release) = (Arc::clone(&stop), Arc::clone(&release));
                let (thread_progress, thread_error) = (Arc::clone(&progress), Arc::clone(&audio_error));
                let handle = thread::Builder::new()
                    .name("nsh-media-audio".into())
                    .spawn(move || {
                        run_audio_thread(
                            shared,
                            mixer,
                            stream,
                            thread_progress,
                            thread_stop,
                            thread_release,
                            thread_error,
                        )
                    })
                    .map_err(|error| MediaError::io("spawn the audio thread", error))?;
                Some(handle)
            }
            _ => None,
        };
        Ok(Self { writer, dxgi, video_stream, audio, stop, release, progress, audio_error, _startup: startup })
    }

    fn write_video(&mut self, index: u64, frame: &Frame, fps: Fps) -> Result<(), MediaError> {
        let stride = aligned_nv12_stride(frame.size().width);
        let bytes = yuv::nv12(frame, stride)?;
        let start = video_time(index, fps);
        let duration = video_time(index + 1, fps) - start;
        let sample = match self.dxgi.as_mut().and_then(|dxgi| {
            dxgi.create_nv12_sample(&bytes, frame.size().width, frame.size().height, stride, start, duration)
        }) {
            Some(dxgi_sample) => dxgi_sample,
            None => sample_from(&bytes, start, duration)?,
        };
        write_sample(&self.writer.0, self.video_stream, &sample, &self.stop)
    }

    fn finish(mut self) -> Result<(), MediaError> {
        // SAFETY: NotifyEndOfSegment marks the end of the video stream; no video sample follows it.
        if let Err(error) = unsafe { self.writer.0.NotifyEndOfSegment(self.video_stream) } {
            self.halt();
            return Err(mf_error("ending the video", &error, None));
        }
        self.release.store(true, Ordering::Release);
        let joined = match self.audio.take() {
            Some(audio) => self.wait_audio(audio),
            None => Ok(()),
        };
        if let Some(error) = lock(&self.audio_error).take() {
            return Err(error);
        }
        joined?;
        if self.stop.load(Ordering::Acquire) {
            return Err(MediaError::writer("the encode was cancelled"));
        }
        // SAFETY: every stream has ended, and the writer is not used after this call.
        unsafe { self.writer.0.Finalize() }.map_err(|error| mf_error("finishing the file", &error, None))
    }

    fn wait_audio(&self, audio: JoinHandle<()>) -> Result<(), MediaError> {
        let mut seen = self.progress.load(Ordering::Acquire);
        let mut changed = Instant::now();
        let mut flushed = false;
        loop {
            if audio.is_finished() {
                return audio.join().map_err(|_| MediaError::writer("the audio thread panicked"));
            }
            if self.stop.load(Ordering::Acquire) && !flushed {
                flush_all(&self.writer.0);
                flushed = true;
            }
            let now = self.progress.load(Ordering::Acquire);
            if now != seen {
                seen = now;
                changed = Instant::now();
            }
            if changed.elapsed() > AUDIO_STALL_LIMIT {
                self.stop.store(true, Ordering::Release);
                flush_all(&self.writer.0);
                return Err(MediaError::writer(format!(
                    "the audio stalled: no audio was written for {} s",
                    AUDIO_STALL_LIMIT.as_secs()
                )));
            }
            thread::sleep(POLL);
        }
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.release.store(true, Ordering::Release);
        flush_all(&self.writer.0);
        if let Some(audio) = self.audio.take() {
            let started = Instant::now();
            while !audio.is_finished() && started.elapsed() < STOP_LIMIT {
                thread::sleep(POLL);
            }
        }
    }

    fn abandon(mut self) {
        self.halt();
    }
}

#[cfg(target_os = "windows")]
fn run_audio_thread(
    writer: SharedWriter,
    mixer: Mixer,
    stream: u32,
    progress: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    error_slot: Arc<Mutex<Option<MediaError>>>,
) {
    let outcome = match Com::new() {
        Ok(com) => {
            let outcome = audio_session(&writer, mixer, stream, &progress, &stop, &release);
            if outcome.is_err() || stop.load(Ordering::Acquire) {
                flush_all(&writer.0);
            }
            drop(writer);
            drop(com);
            outcome
        }
        Err(error) => {
            drop(writer);
            Err(error)
        }
    };
    if let Err(error) = outcome {
        *lock(&error_slot) = Some(error);
        stop.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "windows")]
fn audio_session(
    writer: &SharedWriter,
    mixer: Mixer,
    stream: u32,
    progress: &AtomicU64,
    stop: &AtomicBool,
    release: &AtomicBool,
) -> Result<(), MediaError> {
    write_audio(writer, mixer, stream, progress, stop)?;
    while !stop.load(Ordering::Acquire) && !release.load(Ordering::Acquire) {
        thread::sleep(IDLE_POLL);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn write_audio(
    writer: &SharedWriter,
    mut mixer: Mixer,
    stream: u32,
    progress: &AtomicU64,
    stop: &AtomicBool,
) -> Result<(), MediaError> {
    let mut block = Vec::new();
    let mut written = 0u64;
    loop {
        let frames = mixer.next_block(&mut block)?;
        if frames == 0 {
            break;
        }
        let bytes: Vec<u8> = block.iter().flat_map(|sample| to_i16(*sample).to_le_bytes()).collect();
        let start = audio_time(written);
        let sample = sample_from(&bytes, start, audio_time(written + frames as u64) - start)?;
        write_sample(&writer.0, stream, &sample, stop)?;
        written += frames as u64;
        progress.store(written, Ordering::Release);
    }
    // SAFETY: NotifyEndOfSegment marks the end of this stream; no sample of it follows.
    unsafe { writer.0.NotifyEndOfSegment(stream) }.map_err(|error| mf_error("ending the audio", &error, None))
}

#[cfg(target_os = "windows")]
fn flush_all(writer: &IMFSinkWriter) {
    // SAFETY: flushing every stream is allowed at any time on a live writer.
    let _ = unsafe { writer.Flush(MF_SINK_WRITER_ALL_STREAMS.0) };
}

#[cfg(target_os = "windows")]
struct Com;

#[cfg(target_os = "windows")]
impl Com {
    fn new() -> Result<Self, MediaError> {
        // SAFETY: initialises COM on this thread; Drop undoes it on the same thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|error| mf_error("initialising COM", &error, None))?;
        Ok(Self)
    }
}

#[cfg(target_os = "windows")]
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx on this thread.
        unsafe { CoUninitialize() };
    }
}

#[cfg(target_os = "windows")]
struct Startup {
    api: &'static Api,
    _com: Com,
}

#[cfg(target_os = "windows")]
impl Startup {
    fn new(api: &'static Api) -> Result<Self, MediaError> {
        let com = Com::new()?;
        // SAFETY: paired with the MFShutdown in Drop.
        check(unsafe { (api.startup)(MF_VERSION, MFSTARTUP_FULL) }, "starting Media Foundation", None)?;
        Ok(Self { api, _com: com })
    }
}

#[cfg(target_os = "windows")]
impl Drop for Startup {
    fn drop(&mut self) {
        // SAFETY: balances the MFStartup in Startup::new.
        let _ = unsafe { (self.api.shutdown)() };
    }
}

#[cfg(target_os = "windows")]
type D3d11CreateDeviceFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    *mut c_void,
    u32,
    *const u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut u32,
    *mut *mut c_void,
) -> HRESULT;

#[cfg(target_os = "windows")]
type CreateDxgiManagerFn = unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT;

#[cfg(target_os = "windows")]
struct Api {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    create_attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    create_media_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_aligned_memory_buffer: unsafe extern "system" fn(u32, u32, *mut *mut c_void) -> HRESULT,
    create_sample: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_sink_writer: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT,
    enum_encoders: unsafe extern "system" fn(
        GUID,
        u32,
        *const MFT_REGISTER_TYPE_INFO,
        *const MFT_REGISTER_TYPE_INFO,
        *mut *mut *mut c_void,
        *mut u32,
    ) -> HRESULT,
    create_dxgi_manager: Result<CreateDxgiManagerFn, String>,
    d3d11_create_device: Result<D3d11CreateDeviceFn, String>,
}

#[cfg(target_os = "windows")]
static API: OnceLock<Result<Api, String>> = OnceLock::new();

#[cfg(target_os = "windows")]
fn api() -> Result<&'static Api, MediaError> {
    API.get_or_init(load_api).as_ref().map_err(|message| MediaError::native(message.clone()))
}

#[cfg(target_os = "windows")]
fn load_api() -> Result<Api, String> {
    let mfplat = module("mfplat.dll")?;
    let mfreadwrite = module("mfreadwrite.dll")?;
    let create_dxgi_manager = symbol(mfplat, "MFCreateDXGIDeviceManager");
    let d3d11_create_device = module("d3d11.dll").and_then(|d3d11| symbol(d3d11, "D3D11CreateDevice"));
    Ok(Api {
        startup: symbol(mfplat, "MFStartup")?,
        shutdown: symbol(mfplat, "MFShutdown")?,
        create_attributes: symbol(mfplat, "MFCreateAttributes")?,
        create_media_type: symbol(mfplat, "MFCreateMediaType")?,
        create_aligned_memory_buffer: symbol(mfplat, "MFCreateAlignedMemoryBuffer")?,
        create_sample: symbol(mfplat, "MFCreateSample")?,
        create_sink_writer: symbol(mfreadwrite, "MFCreateSinkWriterFromURL")?,
        enum_encoders: symbol(mfplat, "MFTEnumEx")?,
        create_dxgi_manager,
        d3d11_create_device,
    })
}

#[cfg(target_os = "windows")]
fn module(name: &str) -> Result<HMODULE, String> {
    let wide: Vec<u16> = name.encode_utf16().chain(once(0)).collect();
    // SAFETY: the name is NUL-terminated and lives for the call; no file handle is given.
    unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|error| format!("Media Foundation is not installed: {name} could not be loaded ({error})"))
}

#[cfg(target_os = "windows")]
fn symbol<T: Copy>(module: HMODULE, name: &str) -> Result<T, String> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    // SAFETY: the name is NUL-terminated and lives for the call; the module stays loaded for the process.
    let address = unsafe { GetProcAddress(module, PCSTR(bytes.as_ptr())) }
        .ok_or_else(|| format!("Media Foundation has no {name}"))?;
    // SAFETY: T is a function-pointer type of Api, the size of a pointer, and the export has that signature.
    Ok(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&address) })
}

#[cfg(target_os = "windows")]
fn activate_friendly_name(activate: &IMFActivate) -> Option<String> {
    let mut raw_ptr = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: GetAllocatedString allocates a wide string via CoTaskMemAlloc that we free below.
    unsafe { activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut raw_ptr, &mut len) }.ok()?;
    if raw_ptr.is_null() {
        return None;
    }
    // SAFETY: `raw_ptr` is NUL-terminated UTF-16 allocated by GetAllocatedString.
    let text = unsafe { raw_ptr.to_string() }.ok();
    // SAFETY: `raw_ptr` was allocated with CoTaskMemAlloc by GetAllocatedString.
    unsafe { CoTaskMemFree(Some(raw_ptr.as_ptr().cast())) };
    text
}

#[cfg(target_os = "windows")]
fn encoder_installed(codec: Codec, hardware: Hardware) -> Result<bool, MediaError> {
    let api = api()?;
    let subtype = match codec {
        Codec::Hevc => MFVideoFormat_HEVC,
        _ => MFVideoFormat_H264,
    };
    let flags = hardware_enum_flags(hardware);
    let _ = MFT_ENUM_FLAG_HARDWARE;
    thread::scope(|scope| {
        scope
            .spawn(move || -> Result<bool, MediaError> {
                let _startup = Startup::new(api)?;
                let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype };
                let mut activates: *mut *mut c_void = ptr::null_mut();
                let mut count = 0u32;
                // SAFETY: the output type lives for the call; the array and its items are released below.
                check(
                    unsafe {
                        (api.enum_encoders)(
                            MFT_CATEGORY_VIDEO_ENCODER,
                            flags,
                            ptr::null(),
                            &output,
                            &mut activates,
                            &mut count,
                        )
                    },
                    "looking for an encoder",
                    None,
                )?;
                let mut matched = false;
                for index in 0..count as usize {
                    // SAFETY: MFTEnumEx returns `count` owned IMFActivate references in its array.
                    let activate = unsafe { IMFActivate::from_raw(*activates.add(index)) };
                    if !requires_hardware_mft(hardware) {
                        matched = true;
                    } else if let Some(name) = activate_friendly_name(&activate)
                        && vendor_matches_hardware(hardware, &name)
                    {
                        matched = true;
                    }
                    drop(activate);
                }
                if !activates.is_null() {
                    // SAFETY: the array was allocated by MFTEnumEx with CoTaskMemAlloc.
                    unsafe { CoTaskMemFree(Some(activates.cast_const().cast())) };
                }
                Ok(matched)
            })
            .join()
            .unwrap_or_else(|_| Err(MediaError::writer("the encoder probe thread panicked")))
    })
}

#[cfg(target_os = "windows")]
fn sink_attributes(api: &Api, config: &EncoderConfig, dxgi: Option<&DxgiDevice>) -> Result<IMFAttributes, MediaError> {
    let count = if dxgi.is_some() { 4 } else { 3 };
    let attributes = attributes(api, count)?;
    set_u32(&attributes, &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, u32::from(config.hardware != Hardware::Software))?;
    // why: Media Foundation's built-in throttler sleeps on Windows' coarse 15.6 ms timer; write_sample bounds queues instead.
    set_u32(&attributes, &MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
    if config.draft {
        let _ = set_u32(&attributes, &MF_LOW_LATENCY, 1);
    }
    if let Some(dxgi) = dxgi {
        // SAFETY: `dxgi.manager` is a live IMFDXGIDeviceManager on this thread.
        unsafe { attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &dxgi.manager) }
            .map_err(|error| mf_error("attaching the DXGI device manager", &error, None))?;
    }
    // why: MF_MPEG4SINK_MOOV_BEFORE_MDAT fails Finalize() with E_ACCESSDENIED (0x80070005) on MFCreateSinkWriterFromURL's byte stream.
    Ok(attributes)
}

#[cfg(target_os = "windows")]
fn add_video_stream(writer: &IMFSinkWriter, config: &EncoderConfig) -> Result<u32, MediaError> {
    let subject = Some((codec_label(config.codec), Some(config.size)));
    let (subtype, profile) = match config.codec {
        Codec::H264 => (MFVideoFormat_H264, Some(H264_PROFILE_HIGH)),
        Codec::Hevc => (MFVideoFormat_HEVC, None),
        other => return Err(MediaError::invalid_config(format!("Media Foundation cannot encode {other}"))),
    };
    let output = video_type(config, &subtype)?;
    set_u32(&output, &MF_MT_AVG_BITRATE, video_bitrate(config)?)?;
    if let Some(profile) = profile {
        set_u32(&output, &MF_MT_MPEG2_PROFILE, profile)?;
    }
    // SAFETY: the output type is complete; AddStream copies what it needs.
    let stream =
        unsafe { writer.AddStream(&output) }.map_err(|error| mf_error("adding the video stream", &error, subject))?;
    let input = video_type(config, &MFVideoFormat_NV12)?;
    set_u32(&input, &MF_MT_DEFAULT_STRIDE, aligned_nv12_stride(config.size.width) as u32)?;
    // SAFETY: the input type matches the NV12 frames that `write_video` writes.
    unsafe { writer.SetInputMediaType(stream, &input, None::<&IMFAttributes>) }
        .map_err(|error| mf_error("setting the NV12 input", &error, subject))?;
    configure_codec_api(writer, stream, config);
    Ok(stream)
}

#[cfg(target_os = "windows")]
fn configure_codec_api(writer: &IMFSinkWriter, stream: u32, config: &EncoderConfig) {
    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: GUIDs live for the call; `raw` receives an owned ICodecAPI reference on success.
    if unsafe { writer.GetServiceForStream(stream, &GUID::zeroed(), &ICodecAPI::IID, &mut raw) }.is_err()
        || raw.is_null()
    {
        return;
    }
    // SAFETY: a successful call returns a non-null owned ICodecAPI reference.
    let codec_api = unsafe { ICodecAPI::from_raw(raw) };
    let quality_vs_speed = if config.draft { QUALITY_VS_SPEED_DRAFT } else { QUALITY_VS_SPEED_DEFAULT };
    set_codec_u32(&codec_api, &CODECAPI_AVEncCommonQualityVsSpeed, quality_vs_speed);
    if config.draft {
        set_codec_u32(&codec_api, &CODECAPI_AVEncMPVDefaultBPictureCount, 0);
    }
    if config.bitrate.is_none()
        && let Some(crf) = config.crf
    {
        set_codec_u32(&codec_api, &CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_Quality.0 as u32);
        let quality = 100u32.saturating_sub(u32::from(crf).saturating_mul(2)).clamp(1, 100);
        set_codec_u32(&codec_api, &CODECAPI_AVEncCommonQuality, quality);
    }
}

#[cfg(target_os = "windows")]
fn set_codec_u32(codec_api: &ICodecAPI, key: &GUID, value: u32) {
    let variant = VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { ulVal: value },
            }),
        },
    };
    // SAFETY: `key` and `variant` live for the call; MFTs may reject unsupported properties.
    let _ = unsafe { codec_api.SetValue(key, &variant) };
}

pub(crate) fn aligned_nv12_stride(width: u32) -> usize {
    (width as usize).next_multiple_of(NV12_STRIDE_ALIGN)
}

#[cfg(target_os = "windows")]
fn add_audio_stream(writer: &IMFSinkWriter) -> Result<u32, MediaError> {
    let subject = Some(("AAC", None));
    let output = media_type()?;
    set_guid(&output, &MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    set_guid(&output, &MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
    set_audio_common(&output)?;
    set_u32(&output, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AAC_BYTES_PER_SECOND)?;
    set_u32(&output, &MF_MT_AUDIO_BLOCK_ALIGNMENT, 1)?;
    set_u32(&output, &MF_MT_AAC_PAYLOAD_TYPE, 0)?;
    set_u32(&output, &MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, AAC_PROFILE_LEVEL)?;
    // SAFETY: the output type is complete; AddStream copies what it needs.
    let stream =
        unsafe { writer.AddStream(&output) }.map_err(|error| mf_error("adding the audio stream", &error, subject))?;
    let input = media_type()?;
    set_guid(&input, &MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    set_guid(&input, &MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
    set_audio_common(&input)?;
    set_u32(&input, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MIX_RATE * 4)?;
    set_u32(&input, &MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
    // SAFETY: the input type matches the PCM blocks that `write_audio` writes.
    unsafe { writer.SetInputMediaType(stream, &input, None::<&IMFAttributes>) }
        .map_err(|error| mf_error("setting the PCM input", &error, subject))?;
    Ok(stream)
}

#[cfg(target_os = "windows")]
fn set_audio_common(media: &IMFMediaType) -> Result<(), MediaError> {
    set_u32(media, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
    set_u32(media, &MF_MT_AUDIO_SAMPLES_PER_SECOND, MIX_RATE)?;
    set_u32(media, &MF_MT_AUDIO_NUM_CHANNELS, 2)
}

#[cfg(target_os = "windows")]
fn video_type(config: &EncoderConfig, subtype: &GUID) -> Result<IMFMediaType, MediaError> {
    let media = media_type()?;
    set_guid(&media, &MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    set_guid(&media, &MF_MT_SUBTYPE, subtype)?;
    set_u64(&media, &MF_MT_FRAME_SIZE, pack(config.size.width, config.size.height))?;
    set_u64(&media, &MF_MT_FRAME_RATE, pack(config.fps.num(), config.fps.den()))?;
    set_u64(&media, &MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
    set_u32(&media, &MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    set_u32(&media, &MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
    set_u32(&media, &MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
    set_u32(&media, &MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
    set_u32(&media, &MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    Ok(media)
}

pub(crate) fn video_bitrate(config: &EncoderConfig) -> Result<u32, MediaError> {
    let default_bps = crate::default_bitrate_bps(config.size.width, config.size.height, config.fps, config.codec);
    let bits = match (config.bitrate, config.crf) {
        (Some(bitrate), _) => bitrate,
        (None, Some(crf)) => (default_bps as f64 * 2f64.powf((18.0 - f64::from(crf)) / 6.0)).round() as u64,
        (None, None) => default_bps,
    };
    u32::try_from(bits).map_err(|_| MediaError::invalid_config(format!("bit rate {bits} is too large")))
}

#[cfg_attr(not(test), allow(dead_code))]
fn video_time(index: u64, fps: Fps) -> i64 {
    (u128::from(index) * u128::from(fps.den()) * 10_000_000 / u128::from(fps.num())) as i64
}

#[cfg_attr(not(test), allow(dead_code))]
fn audio_time(index: u64) -> i64 {
    (u128::from(index) * 10_000_000 / u128::from(MIX_RATE_WINDOWS)) as i64
}

#[cfg(target_os = "windows")]
fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

#[cfg(target_os = "windows")]
fn codec_label(codec: Codec) -> &'static str {
    match codec {
        Codec::Hevc => "HEVC",
        _ => "H.264",
    }
}

#[cfg(target_os = "windows")]
fn sample_from(bytes: &[u8], time: i64, duration: i64) -> Result<IMFSample, MediaError> {
    let api = api()?;
    let mut buffer_raw: *mut c_void = ptr::null_mut();
    // SAFETY: the out pointer is valid for one write.
    check(
        unsafe { (api.create_aligned_memory_buffer)(bytes.len() as u32, MF_64_BYTE_ALIGNMENT, &mut buffer_raw) },
        "creating a media buffer",
        None,
    )?;
    // SAFETY: a successful call returns an owned reference, which from_raw takes over.
    let buffer = unsafe { IMFMediaBuffer::from_raw(buffer_raw) };
    let mut destination: *mut u8 = ptr::null_mut();
    // SAFETY: Lock gives a pointer to `bytes.len()` writable bytes until Unlock; the copy stays inside them.
    unsafe {
        buffer.Lock(&mut destination, None, None).map_err(|error| mf_error("locking a media buffer", &error, None))?;
        ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
        buffer.Unlock().map_err(|error| mf_error("unlocking a media buffer", &error, None))?;
        buffer.SetCurrentLength(bytes.len() as u32).map_err(|error| mf_error("sizing a media buffer", &error, None))?;
    }
    let mut sample_raw: *mut c_void = ptr::null_mut();
    // SAFETY: the out pointer is valid for one write.
    check(unsafe { (api.create_sample)(&mut sample_raw) }, "creating a sample", None)?;
    // SAFETY: a successful call returns an owned reference, which from_raw takes over.
    let sample = unsafe { IMFSample::from_raw(sample_raw) };
    // SAFETY: the sample and the buffer are live; the times are in 100 ns units.
    unsafe {
        sample.AddBuffer(&buffer).map_err(|error| mf_error("adding a buffer to a sample", &error, None))?;
        sample.SetSampleTime(time).map_err(|error| mf_error("setting a sample time", &error, None))?;
        sample.SetSampleDuration(duration).map_err(|error| mf_error("setting a sample duration", &error, None))?;
    }
    Ok(sample)
}

#[cfg(target_os = "windows")]
fn write_sample(writer: &IMFSinkWriter, stream: u32, sample: &IMFSample, stop: &AtomicBool) -> Result<(), MediaError> {
    wait_for_capacity(writer, stream, stop)?;
    // SAFETY: the writer is writing and the sample matches the stream's input type.
    unsafe { writer.WriteSample(stream, sample) }.map_err(|error| mf_error("writing a sample", &error, None))
}

#[cfg(target_os = "windows")]
fn wait_for_capacity(writer: &IMFSinkWriter, stream: u32, stop: &AtomicBool) -> Result<(), MediaError> {
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(MediaError::writer("the encode was cancelled"));
        }
        let mut stats = MF_SINK_WRITER_STATISTICS {
            cb: std::mem::size_of::<MF_SINK_WRITER_STATISTICS>() as u32,
            ..Default::default()
        };
        // SAFETY: `stats.cb` is initialized to the struct size and lives for the call.
        if unsafe { writer.GetStatistics(stream, &mut stats) }.is_err() {
            return Ok(());
        }
        let in_flight = stats.qwNumSamplesReceived.saturating_sub(stats.qwNumSamplesEncoded);
        if in_flight < MAX_QUEUED_SAMPLES && stats.dwByteCountQueued < MAX_QUEUED_BYTES {
            return Ok(());
        }
        thread::sleep(BACKPRESSURE_POLL);
    }
}

#[cfg(target_os = "windows")]
fn attributes(api: &Api, count: u32) -> Result<IMFAttributes, MediaError> {
    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: the out pointer is valid for one write.
    check(unsafe { (api.create_attributes)(&mut raw, count) }, "creating the writer attributes", None)?;
    // SAFETY: a successful call returns an owned reference, which from_raw takes over.
    Ok(unsafe { IMFAttributes::from_raw(raw) })
}

#[cfg(target_os = "windows")]
fn media_type() -> Result<IMFMediaType, MediaError> {
    let api = api()?;
    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: the out pointer is valid for one write.
    check(unsafe { (api.create_media_type)(&mut raw) }, "creating a media type", None)?;
    // SAFETY: a successful call returns an owned reference, which from_raw takes over.
    Ok(unsafe { IMFMediaType::from_raw(raw) })
}

#[cfg(target_os = "windows")]
fn set_u32(attributes: &IMFAttributes, key: &GUID, value: u32) -> Result<(), MediaError> {
    // SAFETY: the key is a live GUID for the duration of the call.
    unsafe { attributes.SetUINT32(key, value) }.map_err(|error| mf_error("setting a media attribute", &error, None))
}

#[cfg(target_os = "windows")]
fn set_u64(attributes: &IMFAttributes, key: &GUID, value: u64) -> Result<(), MediaError> {
    // SAFETY: the key is a live GUID for the duration of the call.
    unsafe { attributes.SetUINT64(key, value) }.map_err(|error| mf_error("setting a media attribute", &error, None))
}

#[cfg(target_os = "windows")]
fn set_guid(attributes: &IMFAttributes, key: &GUID, value: &GUID) -> Result<(), MediaError> {
    // SAFETY: both GUIDs are live for the duration of the call.
    unsafe { attributes.SetGUID(key, value) }.map_err(|error| mf_error("setting a media attribute", &error, None))
}

#[cfg(target_os = "windows")]
fn remove_reserved(output: &Path) -> Result<(), MediaError> {
    match std::fs::metadata(output) {
        Ok(metadata) if metadata.len() == 0 => std::fs::remove_file(output)
            .map_err(|error| MediaError::io(format!("removing the reserved file {}", output.display()), error)),
        Ok(_) => Err(MediaError::invalid_config(format!("{} already has content", output.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(MediaError::io(format!("checking {}", output.display()), error)),
    }
}

#[cfg(target_os = "windows")]
fn check(result: HRESULT, context: &str, subject: Subject<'_>) -> Result<(), MediaError> {
    result.ok().map_err(|error| mf_error(context, &error, subject))
}

#[cfg(any(target_os = "windows", test))]
type Subject<'a> = Option<(&'a str, Option<FrameSize>)>;

#[cfg(any(target_os = "windows", test))]
fn format_mf_error(context: &str, code: i32, detail: &str, subject: Subject<'_>) -> MediaError {
    if let Some((codec, size)) = subject {
        if code == CODEC_NOT_FOUND {
            return MediaError::invalid_config(format!(
                "no {codec} encoder is installed on this Windows; use --encoder ffmpeg"
            ));
        }
        if code == INVALID_MEDIA_TYPE {
            let at = size.map(|size| format!(" at {size}")).unwrap_or_default();
            return MediaError::native(format!(
                "Media Foundation refused {codec}{at} (HRESULT 0x{:08X}); use --encoder ffmpeg",
                code as u32
            ));
        }
    }
    MediaError::native(format!("{context}: {detail} (HRESULT 0x{:08X})", code as u32))
}

#[cfg(target_os = "windows")]
fn mf_error(context: &str, error: &windows::core::Error, subject: Subject<'_>) -> MediaError {
    format_mf_error(context, error.code().0, &error.to_string(), subject)
}

#[cfg(target_os = "windows")]
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_frame_times_are_exact_and_do_not_drift() {
        let fps = Fps::new(30_000, 1001);
        assert_eq!(video_time(0, fps), 0);
        assert_eq!(video_time(1, fps), 333_666);
        assert_eq!(video_time(30_000, fps), 10_010_000_000);
    }

    #[test]
    fn audio_times_follow_the_48_khz_frames() {
        assert_eq!(audio_time(48_000), 10_000_000);
        assert_eq!(audio_time(1), 208);
    }

    #[test]
    fn bit_rate_from_crf_halves_every_six_steps_and_scales_with_resolution() {
        let mut config = EncoderConfig::new("out.mp4", FrameSize::new(1920, 1080), Fps::new(30, 1), 1, Codec::H264);
        assert_eq!(video_bitrate(&config).unwrap(), 12_000_000);
        config.crf = Some(24);
        assert_eq!(video_bitrate(&config).unwrap(), 6_000_000);
        config.bitrate = Some(8_000_000);
        assert_eq!(video_bitrate(&config).unwrap(), 8_000_000);

        let small = EncoderConfig::new("small.mp4", FrameSize::new(320, 180), Fps::new(30, 1), 1, Codec::H264);
        assert!(video_bitrate(&small).unwrap() <= 2_000_000);
        let uhd = EncoderConfig::new("uhd.mp4", FrameSize::new(3840, 2160), Fps::new(60, 1), 1, Codec::H264);
        let uhd_bps = video_bitrate(&uhd).unwrap();
        assert!((35_000_000..=50_000_000).contains(&uhd_bps), "4k60={uhd_bps}");
    }

    #[test]
    fn hardware_enum_flags_and_vendor_filters_enforce_explicit_hardware() {
        assert_eq!(hardware_enum_flags(Hardware::Software), ENUM_SOFTWARE);
        assert_eq!(hardware_enum_flags(Hardware::Auto), ENUM_ALL);
        assert_eq!(hardware_enum_flags(Hardware::Nvenc), ENUM_HARDWARE);
        assert_eq!(hardware_enum_flags(Hardware::Qsv), ENUM_HARDWARE);
        assert_eq!(hardware_enum_flags(Hardware::Amf), ENUM_HARDWARE);
        assert!(requires_hardware_mft(Hardware::Nvenc));
        assert!(requires_hardware_mft(Hardware::Qsv));
        assert!(requires_hardware_mft(Hardware::Amf));
        assert!(!requires_hardware_mft(Hardware::Auto));
        assert!(!requires_hardware_mft(Hardware::Software));

        assert!(vendor_matches_hardware(Hardware::Nvenc, "NVIDIA H.264 Encoder MFT"));
        assert!(!vendor_matches_hardware(Hardware::Nvenc, "Microsoft H264 Encoder MFT"));
        assert!(vendor_matches_hardware(Hardware::Qsv, "Intel Quick Sync Video H.264 Encoder MFT"));
        assert!(vendor_matches_hardware(Hardware::Amf, "AMD Radeon HEVC Encoder MFT"));
        assert!(check_windows_hardware(Hardware::VideoToolbox).is_err());
        assert!(check_windows_hardware(Hardware::Vaapi).is_err());
        assert!(check_windows_hardware(Hardware::Nvenc).is_ok());
    }

    #[test]
    fn aligned_nv12_stride_rounds_up_to_64_bytes() {
        assert_eq!(aligned_nv12_stride(1920), 1920);
        assert_eq!(aligned_nv12_stride(1280), 1280);
        assert_eq!(aligned_nv12_stride(1000), 1024);
        assert_eq!(aligned_nv12_stride(64), 64);
        assert_eq!(aligned_nv12_stride(2), 64);
    }

    #[test]
    fn nv12_d3d11_descriptors_and_staging_row_copy_handle_pitch_and_flags() {
        let staging = nv12_staging_desc(1920, 1080);
        assert_eq!(staging.format, DXGI_FORMAT_NV12);
        assert_eq!(staging.usage, D3D11_USAGE_STAGING);
        assert_eq!(staging.bind_flags, 0);
        assert_eq!(staging.cpu_access_flags, D3D11_CPU_ACCESS_WRITE);

        let gpu = nv12_gpu_desc(1920, 1080, D3D11_BIND_SHADER_RESOURCE);
        assert_eq!(gpu.format, DXGI_FORMAT_NV12);
        assert_eq!(gpu.usage, D3D11_USAGE_DEFAULT);
        assert_eq!(gpu.bind_flags, D3D11_BIND_SHADER_RESOURCE);
        assert_eq!(gpu.cpu_access_flags, 0);

        let mut src = vec![0u8; 8 * 6];
        for row in 0..6 {
            for col in 0..4 {
                src[row * 8 + col] = (row * 10 + col + 1) as u8;
            }
        }
        let mut dst = vec![0xEEu8; 16 * 6];
        assert!(copy_nv12_rows(&src, 8, &mut dst, 16, 4, 4));
        for row in 0..6 {
            assert_eq!(&dst[row * 16..row * 16 + 4], &src[row * 8..row * 8 + 4]);
        }
        assert!(!copy_nv12_rows(&src[..10], 8, &mut dst, 16, 4, 4));
        assert!(!copy_nv12_rows(&src, 8, &mut dst, 16, 4, 3));
    }

    #[test]
    fn a_missing_encoder_and_a_refused_media_type_have_their_own_messages() {
        let subject = Some(("H.264", None));
        let missing = format_mf_error("adding the video stream", CODEC_NOT_FOUND, "missing", subject);
        assert!(missing.to_string().contains("no H.264 encoder is installed"), "{missing}");
        let refused = format_mf_error(
            "setting the NV12 input",
            INVALID_MEDIA_TYPE,
            "invalid",
            Some(("H.264", Some(FrameSize::new(2, 2)))),
        );
        let text = refused.to_string();
        assert!(text.contains("Media Foundation refused H.264 at 2x2"), "{text}");
        assert!(text.contains("HRESULT 0xC00D36B4"), "{text}");
        let other = format_mf_error("adding the video stream", -1, "err", subject);
        assert!(other.to_string().contains("HRESULT 0xFFFFFFFF"), "{other}");
    }
}
