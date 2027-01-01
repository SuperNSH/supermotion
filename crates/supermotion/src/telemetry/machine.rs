use std::num::NonZero;

use serde_json::{Value, json};

const MAX_MODEL: usize = 64;
const MAX_OS_VERSION: usize = 32;
const MAX_GPUS: usize = 4;
const GIB: u64 = 1 << 30;

pub(super) fn describe() -> Value {
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "os_version": plain(&system::os_version(), MAX_OS_VERSION),
        "arch": std::env::consts::ARCH,
        "cpu": plain(&system::cpu(), MAX_MODEL),
        "cores": std::thread::available_parallelism().map_or(1, NonZero::get),
        "ram_gb": (system::ram_bytes().saturating_add(GIB / 2) / GIB).max(1),
        "gpus": models(system::gpus()),
    })
}

fn models(names: Vec<String>) -> Vec<String> {
    let mut names: Vec<_> = names.iter().map(|name| plain(name, MAX_MODEL)).filter(|name| !name.is_empty()).collect();
    names.sort();
    names.dedup();
    names.truncate(MAX_GPUS);
    names
}

fn plain(text: &str, max: usize) -> String {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "()[]@.,:+/_&'#-".contains(c);
    let kept: String = text.chars().filter(|c| c.is_whitespace() || allowed(*c)).collect();
    let words = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    words[..words.len().min(max)].trim_end().to_owned()
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::CStr;

    pub fn os_version() -> String {
        text(c"kern.osproductversion")
    }

    pub fn cpu() -> String {
        text(c"machdep.cpu.brand_string")
    }

    pub fn ram_bytes() -> u64 {
        let mut value = [0; 8];
        if read(c"hw.memsize", &mut value) == 8 { u64::from_ne_bytes(value) } else { 0 }
    }

    // why: asking Metal for the default device instead would switch a Mac with two GPUs to the discrete one.
    pub fn gpus() -> Vec<String> {
        use objc2_metal::MTLDevice as _;
        objc2_metal::MTLCopyAllDevices().iter().map(|device| device.name().to_string()).collect()
    }

    fn text(name: &CStr) -> String {
        let mut value = [0; 256];
        let length = read(name, &mut value);
        String::from_utf8_lossy(&value[..length]).trim_end_matches('\0').to_owned()
    }

    fn read(name: &CStr, value: &mut [u8]) -> usize {
        let mut length = value.len();
        // SAFETY: the name ends in NUL, and the length passed is that of the buffer the kernel writes to.
        let status = unsafe {
            libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0)
        };
        if status == 0 { length } else { 0 }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::fs::read_to_string;
    use std::path::Path;

    use super::linux_text::{cpu_name, meminfo_bytes, os_release, pci_name, value_of};

    const PCI_IDS: [&str; 3] = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/var/lib/pciutils/pci.ids"];

    pub fn os_version() -> String {
        os_release(&read_to_string("/etc/os-release").unwrap_or_default())
    }

    pub fn cpu() -> String {
        cpu_name(&read_to_string("/proc/cpuinfo").unwrap_or_default())
    }

    pub fn ram_bytes() -> u64 {
        meminfo_bytes(&read_to_string("/proc/meminfo").unwrap_or_default())
    }

    // why: opening Vulkan for the name would load the GPU driver again while a render starts.
    pub fn gpus() -> Vec<String> {
        let Ok(devices) = std::fs::read_dir("/sys/bus/pci/devices") else { return Vec::new() };
        let displays: Vec<_> = devices
            .flatten()
            .map(|device| device.path())
            .filter(|path| hex_file(&path.join("class")).is_some_and(|class| class.starts_with("03")))
            .collect();
        if displays.is_empty() {
            return Vec::new();
        }
        let ids = PCI_IDS.iter().find_map(|path| std::fs::read(path).ok()).unwrap_or_default();
        let ids = String::from_utf8_lossy(&ids);
        displays.iter().filter_map(|path| gpu_name(path, &ids)).collect()
    }

    fn gpu_name(device: &Path, ids: &str) -> Option<String> {
        let address = device.file_name()?.to_str()?;
        let nvidia = read_to_string(format!("/proc/driver/nvidia/gpus/{address}/information")).unwrap_or_default();
        if let Some(model) = value_of(&nvidia, "Model") {
            return Some(model.to_owned());
        }
        Some(pci_name(ids, &hex_file(&device.join("vendor"))?, &hex_file(&device.join("device"))?))
    }

    fn hex_file(path: &Path) -> Option<String> {
        Some(read_to_string(path).ok()?.trim().trim_start_matches("0x").to_owned())
    }
}

#[cfg(any(target_os = "linux", test))]
mod linux_text {
    pub fn value_of<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name.trim() == key).then(|| value.trim())
        })
    }

    pub fn cpu_name(cpuinfo: &str) -> String {
        if let Some(name) = value_of(cpuinfo, "model name") {
            return name.to_owned();
        }
        match (value_of(cpuinfo, "CPU implementer"), value_of(cpuinfo, "CPU part")) {
            (Some(implementer), Some(part)) => format!("ARM {implementer}:{part}"),
            _ => String::new(),
        }
    }

    pub fn meminfo_bytes(meminfo: &str) -> u64 {
        value_of(meminfo, "MemTotal")
            .and_then(|total| total.split_whitespace().next()?.parse::<u64>().ok())
            .map_or(0, |kib| kib.saturating_mul(1024))
    }

    pub fn os_release(text: &str) -> String {
        let field = |key: &str| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .find(|(name, _)| *name == key)
                .map_or("", |(_, value)| value.trim_matches(['"', '\'']))
        };
        format!("{} {}", field("ID"), field("VERSION_ID")).trim().to_owned()
    }

    pub fn pci_name<'a>(ids: &'a str, vendor: &str, device: &str) -> String {
        let brand = match vendor {
            "10de" => "NVIDIA",
            "1002" => "AMD",
            "8086" => "Intel",
            _ => "",
        };
        let after_id =
            |line: &'a str, id: &str| line.strip_prefix(id).filter(|rest| rest.starts_with(char::is_whitespace));
        let listed = ids
            .lines()
            .skip_while(|line| after_id(line, vendor).is_none())
            .skip(1)
            .take_while(|line| line.trim().is_empty() || line.starts_with(['\t', '#']))
            .find_map(|line| after_id(line.strip_prefix('\t')?, device));
        match listed.map(str::trim) {
            Some(name) if name.starts_with(brand) => name.to_owned(),
            Some(name) => format!("{brand} {name}"),
            None => format!("{brand} {vendor}:{device}").trim_start().to_owned(),
        }
    }
}

#[cfg(windows)]
mod system {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::core::{HSTRING, PCWSTR, w};

    pub fn os_version() -> String {
        registry(w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuildNumber"))
    }

    pub fn cpu() -> String {
        registry(w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"), w!("ProcessorNameString"))
    }

    pub fn ram_bytes() -> u64 {
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the struct is writable and its length field holds its size.
        if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() { status.ullTotalPhys } else { 0 }
    }

    pub fn gpus() -> Vec<String> {
        // SAFETY: DXGI has no preconditions, and the factory and adapters are released when dropped.
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
        (0..)
            // SAFETY: an index past the last adapter returns an error, which ends the list.
            .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
            // SAFETY: the adapter is alive.
            .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
            .filter(|adapter| adapter.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .map(|adapter| until_nul(&adapter.Description))
            .collect()
    }

    fn registry(key: PCWSTR, name: PCWSTR) -> String {
        let mut value = [0u16; 256];
        let mut bytes = size_of_val(&value) as u32;
        // SAFETY: both names end in NUL, and the size passed is that of the buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status.is_ok() { until_nul(&value) } else { String::new() }
    }

    fn until_nul(wide: &[u16]) -> String {
        let end = wide.iter().position(|unit| *unit == 0).unwrap_or(wide.len());
        HSTRING::from_wide(&wide[..end]).to_string_lossy()
    }
}

#[cfg(test)]
mod tests {
    use super::linux_text::{cpu_name, meminfo_bytes, os_release, pci_name, value_of};
    use super::*;

    #[test]
    fn this_machine_is_described_with_real_values() {
        let machine = describe();
        assert_ne!(machine["os_version"], "");
        assert!(machine["ram_gb"].as_u64().is_some_and(|gb| gb >= 1), "{machine}");
        if cfg!(not(target_os = "linux")) {
            assert_ne!(machine["cpu"], "");
        }
    }

    #[test]
    fn names_keep_plain_characters_and_a_fixed_length() {
        assert_eq!(plain("  Intel(R)  Core(TM)\ti7 \u{ae}<b>\n", 64), "Intel(R) Core(TM) i7 b");
        assert_eq!(plain("abc defg", 4), "abc");
        let names = ["B", "A", "A", "", "E", "D", "C"].map(String::from).to_vec();
        assert_eq!(models(names), ["A", "B", "C", "D"]);
    }

    #[test]
    fn linux_files_give_the_system_cpu_and_memory() {
        assert_eq!(os_release("NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n"), "ubuntu 24.04");
        assert_eq!(value_of("processor\t: 0\nmodel name\t: AMD EPYC 7763\n", "model name"), Some("AMD EPYC 7763"));
        assert_eq!(meminfo_bytes("MemTotal:       16310156 kB\nMemFree: 1 kB\n"), 16_310_156 * 1024);
    }

    #[test]
    fn a_cpu_without_a_model_name_is_named_by_its_arm_ids() {
        assert_eq!(cpu_name("model name\t: AMD EPYC 7763\nCPU part\t: 1\n"), "AMD EPYC 7763");
        let arm = "processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd0c\nHardware\t: Some Board\n";
        assert_eq!(cpu_name(arm), "ARM 0x41:0xd0c");
        assert_eq!(cpu_name("Hardware\t: Some Board\n"), "");
    }

    #[test]
    fn an_absurd_memory_total_does_not_overflow() {
        assert_eq!(meminfo_bytes("MemTotal: 18446744073709551615 kB\n"), u64::MAX);
    }

    #[test]
    fn a_system_without_a_version_has_no_stray_space() {
        assert_eq!(os_release("ID=arch\n"), "arch");
        assert_eq!(os_release(""), "");
    }

    #[test]
    fn a_pci_list_is_read_by_whole_ids_and_names_the_brand_once() {
        let ids = "10de0  Other\n\t2684  Wrong vendor\n10de  NVIDIA Corporation\n\t26840  Wrong device\n\n\t2684  AD102\n1002  AMD\n\t73bf  AMD Radeon RX 6900\n";
        assert_eq!(pci_name(ids, "10de", "2684"), "NVIDIA AD102");
        assert_eq!(pci_name(ids, "1002", "73bf"), "AMD Radeon RX 6900");
        assert_eq!(pci_name("1a03  ASPEED\n\t2000  Graphics\n", "1a03", "2000"), "Graphics");
    }

    #[test]
    fn a_pci_id_from_the_list_or_kept_as_a_number() {
        let ids = "# list\n1002  AMD\n\t2684  Wrong\n10de  NVIDIA Corporation\n\t2684  AD102 [GeForce RTX 4090]\n\t\t10de 16f4  Board\n8086  Intel\n";
        assert_eq!(pci_name(ids, "10de", "2684"), "NVIDIA AD102 [GeForce RTX 4090]");
        assert_eq!(pci_name(ids, "10de", "9999"), "NVIDIA 10de:9999");
        assert_eq!(pci_name("", "1a03", "2000"), "1a03:2000");
    }
}
