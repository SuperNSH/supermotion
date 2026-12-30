use std::{
    collections::BTreeSet,
    path::PathBuf,
    pin::pin,
    process::{Command, Stdio},
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
};

use nsh_media::{ffmpeg_binary, ffprobe_binary};
use nsh_render::{GpuAdapterInfo, NO_ADAPTER};

use crate::{prep, voice};

const ENCODERS: [&str; 5] = ["libx264", "libx265", "libvpx-vp9", "prores_ks", "gif"];
const OPTIONAL_ENCODERS: [&str; 4] = ["h264_nvenc", "hevc_nvenc", "av1_nvenc", "libsvtav1"];
const MIN_FFMPEG_VERSION: (u32, u32) = (5, 1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

const WITHOUT_FFMPEG: Status = if cfg!(target_os = "macos") { Status::Warn } else { Status::Fail };
const NATIVE_MEDIA: &str = if cfg!(target_os = "macos") {
    "; without it AVFoundation encodes, and reads H.264, HEVC and ProRes clips"
} else {
    ""
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

impl Check {
    fn new(name: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { name, status, detail: detail.into() }
    }
}

pub(crate) fn run() -> Vec<Check> {
    nsh_render::prepare_vulkan_icd();
    let (ffmpeg, ffprobe, encoders_listing, filters_listing, gpu, speech, transcribe) = thread::scope(|scope| {
        let ffmpeg = scope.spawn(|| version_line(&ffmpeg_binary()));
        let ffprobe = scope.spawn(|| version_line(&ffprobe_binary()));
        let encoders = scope.spawn(probe_encoders_listing);
        let filters = scope.spawn(probe_filters_listing);
        let gpu = scope.spawn(gpu_check);
        let voice_tools = scope.spawn(|| (speech_check(), transcribe_check()));
        let ffmpeg = ffmpeg.join().unwrap_or(None);
        let ffprobe = ffprobe.join().unwrap_or(None);
        let encoders = encoders.join().unwrap_or_default();
        let filters = filters.join().unwrap_or_default();
        let gpu = gpu.join().unwrap_or_else(|_| Check::new("gpu", Status::Warn, "GPU probe panicked"));
        let (speech, transcribe) = voice_tools.join().unwrap_or_else(|_| {
            (
                Check::new("speech", Status::Warn, "speech probe panicked"),
                Check::new("transcribe", Status::Warn, "transcribe probe panicked"),
            )
        });
        (ffmpeg, ffprobe, encoders, filters, gpu, speech, transcribe)
    });
    let encoders = if ffmpeg.is_some() {
        encoders_summary(&encoders_listing)
    } else {
        Check::new("encoders", WITHOUT_FFMPEG, "ffmpeg is needed to list its encoders")
    };
    let filters = if ffmpeg.is_some() {
        filters_summary(&filters_listing)
    } else {
        Check::new("prep filters", WITHOUT_FFMPEG, "ffmpeg is needed by prep")
    };
    vec![
        ffmpeg_check(ffmpeg.as_deref()),
        match &ffprobe {
            Some(line) => Check::new("ffprobe", Status::Ok, line.clone()),
            None => Check::new(
                "ffprobe",
                WITHOUT_FFMPEG,
                format!("{} did not run: install ffprobe or set FFPROBE", ffprobe_binary()),
            ),
        },
        encoders,
        filters,
        native_check(),
        fonts_check(),
        gpu,
        painters_check(),
        speech,
        transcribe,
    ]
}

pub(crate) fn version_line(binary: &str) -> Option<String> {
    let output = Command::new(binary)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    String::from_utf8_lossy(&output.stdout).lines().next().map(|line| line.trim().to_owned())
}

fn ffmpeg_check(version: Option<&str>) -> Check {
    let Some(line) = version else {
        return Check::new(
            "ffmpeg",
            WITHOUT_FFMPEG,
            format!("{} did not run: install ffmpeg or set FFMPEG{NATIVE_MEDIA}", ffmpeg_binary()),
        );
    };
    match parse_ffmpeg_version(line) {
        Some(parsed) if parsed < MIN_FFMPEG_VERSION => {
            Check::new("ffmpeg", Status::Warn, format!("{line} (ffmpeg 5.1+ recommended for <Video>)"))
        }
        _ => Check::new("ffmpeg", Status::Ok, line.to_owned()),
    }
}

fn parse_ffmpeg_version(line: &str) -> Option<(u32, u32)> {
    let token = line.strip_prefix("ffmpeg version ")?.split_whitespace().next()?;
    let token = token.strip_prefix('n').unwrap_or(token);
    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor_raw = parts.next()?;
    let minor_digits = minor_raw.split(|c: char| !c.is_ascii_digit()).next()?;
    let minor = minor_digits.parse::<u32>().ok()?;
    Some((major, minor))
}

fn probe_encoders_listing() -> String {
    Command::new(ffmpeg_binary())
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

fn encoders_summary(listing: &str) -> Check {
    let available = encoder_names(listing);
    let missing: Vec<&str> = ENCODERS.into_iter().filter(|name| !available.contains(*name)).collect();
    let present: Vec<&str> = ENCODERS.into_iter().filter(|name| available.contains(*name)).collect();
    let optional: Vec<&str> = OPTIONAL_ENCODERS.into_iter().filter(|name| available.contains(*name)).collect();
    let absent_optional: Vec<&str> = OPTIONAL_ENCODERS.into_iter().filter(|name| !available.contains(*name)).collect();
    let optional_detail = if optional.is_empty() {
        format!("; optional absent: {}", OPTIONAL_ENCODERS.join(", "))
    } else if absent_optional.is_empty() {
        format!("; optional: {}", optional.join(", "))
    } else {
        format!("; optional: {} (absent: {})", optional.join(", "), absent_optional.join(", "))
    };
    if missing.is_empty() {
        Check::new("encoders", Status::Ok, format!("{}{optional_detail}", present.join(", ")))
    } else {
        Check::new(
            "encoders",
            Status::Warn,
            format!("missing {}; present {}{optional_detail}", missing.join(", "), present.join(", ")),
        )
    }
}

fn probe_filters_listing() -> String {
    Command::new(ffmpeg_binary())
        .args(["-hide_banner", "-filters"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

fn filters_summary(listing: &str) -> Check {
    let available = prep::filter_names(listing);
    let missing: Vec<&str> = prep::FILTERS.into_iter().filter(|name| !available.contains(name)).collect();
    if missing.is_empty() {
        Check::new("prep filters", Status::Ok, prep::FILTERS.join(", "))
    } else {
        Check::new("prep filters", Status::Warn, format!("prep cannot run without {}", missing.join(", ")))
    }
}

fn encoder_names(listing: &str) -> BTreeSet<String> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (Some(flags), Some(name)) = (fields.next(), fields.next()) else {
                return None;
            };
            let is_encoder = flags.len() == 6 && matches!(flags.as_bytes()[0], b'V' | b'A' | b'S');
            (is_encoder && name != "=").then(|| name.to_owned())
        })
        .collect()
}

fn native_check() -> Check {
    if cfg!(target_os = "macos") {
        Check::new("native", Status::Ok, "AVFoundation: H.264, HEVC, HEVC with alpha, ProRes")
    } else if cfg!(target_os = "windows") {
        Check::new("native", Status::Ok, "Media Foundation: H.264, HEVC")
    } else if cfg!(target_os = "linux") {
        Check::new("native", Status::Ok, "GStreamer: H.264, HEVC, VP9 (its plugins are not probed here)")
    } else {
        Check::new("native", Status::Warn, "no native encoder on this platform: use ffmpeg")
    }
}

fn fonts_check() -> Check {
    let found = font_directories().into_iter().filter(|dir| dir.is_dir()).count();
    if found == 0 {
        Check::new(
            "fonts",
            Status::Warn,
            "bundled Inter Regular, SemiBold and Bold are compiled in; no system font folder found for --system-fonts",
        )
    } else {
        Check::new(
            "fonts",
            Status::Ok,
            format!("bundled Inter Regular, SemiBold and Bold; {found} system font folder(s) for --system-fonts"),
        )
    }
}

fn font_directories() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let system_root = std::env::var_os("SYSTEMROOT");
    let prefix = std::env::var_os("PREFIX");
    font_directories_for(std::env::consts::OS, home.as_deref(), system_root.as_deref(), prefix.as_deref())
}

fn font_directories_for(
    target_os: &str,
    home: Option<&std::ffi::OsStr>,
    system_root: Option<&std::ffi::OsStr>,
    prefix: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    let home = home.filter(|value| !value.is_empty()).map(PathBuf::from);
    let mut dirs = Vec::new();
    match target_os {
        "macos" => {
            dirs.push(PathBuf::from("/System/Library/Fonts"));
            dirs.push(PathBuf::from("/Library/Fonts"));
            dirs.extend(home.map(|home| home.join("Library/Fonts")));
        }
        "windows" => {
            let root = system_root
                .filter(|value| !value.is_empty())
                .map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
            dirs.push(root.join("Fonts"));
        }
        "android" => {
            dirs.push(PathBuf::from("/system/fonts"));
            dirs.push(PathBuf::from("/product/fonts"));
            dirs.push(PathBuf::from("/system_ext/fonts"));
            dirs.push(PathBuf::from("/data/fonts/files"));
            if let Some(prefix) = prefix.filter(|value| !value.is_empty()) {
                dirs.push(PathBuf::from(prefix).join("share/fonts"));
            }
            dirs.extend(home.map(|home| home.join(".local/share/fonts")));
        }
        _ => {
            dirs.push(PathBuf::from("/usr/share/fonts"));
            dirs.push(PathBuf::from("/usr/local/share/fonts"));
            dirs.extend(home.map(|home| home.join(".local/share/fonts")));
        }
    }
    dirs
}

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

fn gpu_backend_order() -> Vec<wgpu::Backends> {
    gpu_backend_order_for(std::env::consts::OS)
}

fn gpu_backend_order_for(target_os: &str) -> Vec<wgpu::Backends> {
    match target_os {
        "linux" | "android" => vec![wgpu::Backends::VULKAN, wgpu::Backends::GL, wgpu::Backends::PRIMARY],
        "windows" => vec![wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::PRIMARY | wgpu::Backends::GL],
        "macos" => vec![wgpu::Backends::METAL, wgpu::Backends::PRIMARY | wgpu::Backends::GL],
        _ => vec![wgpu::Backends::PRIMARY | wgpu::Backends::GL],
    }
}

fn adapter_rank(device_type: wgpu::DeviceType) -> u8 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

fn probe_gpu_adapter() -> Result<GpuAdapterInfo, String> {
    nsh_render::prepare_vulkan_icd();
    let order = gpu_backend_order();
    let mut last = NO_ADAPTER.to_owned();
    for (index, &backends) in order.iter().enumerate() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::DISCARD_HAL_LABELS.with_env(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapters = block_on(instance.enumerate_adapters(backends));
        let infos: Vec<wgpu::AdapterInfo> = adapters.iter().map(wgpu::Adapter::get_info).collect();
        let allow_cpu = index + 1 == order.len();
        if let Some(best) = infos
            .iter()
            .filter(|info| allow_cpu || info.device_type != wgpu::DeviceType::Cpu)
            .min_by_key(|info| adapter_rank(info.device_type))
        {
            return Ok(GpuAdapterInfo::from_wgpu(best));
        }
        if adapters.is_empty() && last == NO_ADAPTER {
            last = format!("{NO_ADAPTER} (no adapter on {backends:?})");
        }
    }
    Err(last)
}

fn gpu_check() -> Check {
    gpu_check_from(probe_gpu_adapter())
}

fn gpu_check_from(result: Result<GpuAdapterInfo, String>) -> Check {
    match result {
        Ok(info) => {
            let label = format!("{} ({}, {})", info.name, info.device_type, info.backend);
            if info.is_cpu {
                Check::new("gpu", Status::Warn, format!("{label}; software adapter, GPU rendering will be slow"))
            } else {
                Check::new("gpu", Status::Ok, label)
            }
        }
        Err(error) => Check::new("gpu", Status::Warn, format!("{error}; CPU compositions are unaffected")),
    }
}

fn speech_check() -> Check {
    let found = voice::speech_engines();
    if found.is_empty() {
        Check::new(
            "speech",
            Status::Warn,
            "no speech engine: install say (macOS) or espeak-ng; voice also takes --engine command",
        )
    } else {
        Check::new("speech", Status::Ok, found.join(", "))
    }
}

fn transcribe_check() -> Check {
    let found = voice::transcribers();
    if found.is_empty() {
        Check::new(
            "transcribe",
            Status::Warn,
            "no transcriber: install whisper.cpp (whisper-cli) or openai whisper; transcribe also takes --engine command",
        )
    } else {
        Check::new("transcribe", Status::Ok, found.join(", "))
    }
}

fn painters_check() -> Check {
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let sw = (cores * 3 / 4).clamp(1, 12);
    let light = cores.saturating_sub(2).clamp(1, 16);
    let gpu = cores.clamp(1, 4);
    Check::new(
        "painters",
        Status::Ok,
        format!(
            "{cores} core(s): defaults to {sw} (software video), {light} (frames/native/VideoToolbox), {gpu} (GPU)"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_names_come_from_the_second_field_of_each_flagged_line() {
        let listing = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n V....D libx264              libx264 H.264 / AVC\n A....D aac                  AAC\n VFS... prores_ks            Apple ProRes (iCodec Pro) (codec prores)\n V....D gif                  GIF (Graphics Interchange Format)\n";
        let names: Vec<String> = encoder_names(listing).into_iter().collect();
        assert_eq!(names, ["aac", "gif", "libx264", "prores_ks"]);
    }

    #[test]
    fn encoders_summary_reports_nvenc_and_svtav1_without_warning_when_absent() {
        let base = " V....D libx264 x\n V....D libx265 x\n V....D libvpx-vp9 x\n V....D prores_ks x\n V....D gif x\n";
        let without_optional = encoders_summary(base);
        assert_eq!(without_optional.status, Status::Ok);
        assert!(without_optional.detail.contains("optional absent: h264_nvenc, hevc_nvenc, av1_nvenc, libsvtav1"));

        let with_nvenc = format!("{base} V....D h264_nvenc x\n V....D hevc_nvenc x\n V....D libsvtav1 x\n");
        let summary = encoders_summary(&with_nvenc);
        assert_eq!(summary.status, Status::Ok);
        assert!(summary.detail.contains("optional: h264_nvenc, hevc_nvenc, libsvtav1 (absent: av1_nvenc)"));
    }

    #[test]
    fn ffmpeg_version_warns_below_5_1() {
        assert_eq!(parse_ffmpeg_version("ffmpeg version 5.1.2-0ubuntu1 Copyright"), Some((5, 1)));
        assert_eq!(parse_ffmpeg_version("ffmpeg version n6.1.1 Copyright"), Some((6, 1)));
        assert_eq!(parse_ffmpeg_version("ffmpeg version N-118257-g1234567"), None);

        assert_eq!(ffmpeg_check(Some("ffmpeg version 5.0.3")).status, Status::Warn);
        assert_eq!(ffmpeg_check(Some("ffmpeg version 4.4.2")).status, Status::Warn);
        assert_eq!(ffmpeg_check(Some("ffmpeg version 5.1.0")).status, Status::Ok);
        assert_eq!(ffmpeg_check(Some("ffmpeg version 7.1.1")).status, Status::Ok);
        assert_eq!(ffmpeg_check(Some("ffmpeg version N-118257-g1234567")).status, Status::Ok);
    }

    #[test]
    fn gpu_check_warns_on_cpu_adapter_and_reports_details() {
        let cpu = gpu_check_from(Ok(GpuAdapterInfo {
            name: "llvmpipe".to_owned(),
            device_type: "cpu",
            backend: "vulkan",
            is_cpu: true,
        }));
        assert_eq!(cpu.status, Status::Warn);
        assert!(cpu.detail.contains("llvmpipe (cpu, vulkan)"));

        let discrete = gpu_check_from(Ok(GpuAdapterInfo {
            name: "NVIDIA T4".to_owned(),
            device_type: "discrete",
            backend: "vulkan",
            is_cpu: false,
        }));
        assert_eq!(discrete.status, Status::Ok);
        assert_eq!(discrete.detail, "NVIDIA T4 (discrete, vulkan)");
    }

    #[test]
    fn the_checks_name_each_part_of_the_pipeline() {
        let names: Vec<&str> = run().iter().map(|check| check.name).collect();
        assert_eq!(
            names,
            [
                "ffmpeg",
                "ffprobe",
                "encoders",
                "prep filters",
                "native",
                "fonts",
                "gpu",
                "painters",
                "speech",
                "transcribe"
            ]
        );
    }

    #[test]
    fn android_doctor_checks_system_fonts_and_prefers_vulkan() {
        use std::ffi::OsStr;

        let dirs = font_directories_for("android", None, None, Some(OsStr::new("/data/data/com.termux/files/usr")));
        assert!(dirs.contains(&PathBuf::from("/system/fonts")));
        assert!(dirs.contains(&PathBuf::from("/product/fonts")));
        assert!(dirs.contains(&PathBuf::from("/data/data/com.termux/files/usr/share/fonts")));
        assert_eq!(gpu_backend_order_for("android").first(), Some(&wgpu::Backends::VULKAN));
    }
}
