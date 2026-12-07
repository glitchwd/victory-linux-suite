use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct HostInfo {
    pub os_name: String,
    pub distro_id: String,
    pub distro_like: String,
    pub kernel: String,
    pub cpu: String,
    pub cpu_threads: usize,
    pub gpu: String,
    pub driver: String,
    pub vram: String,
    pub vram_total_mib: Option<u64>,
    pub has_nvidia_smi: bool,
    pub avx2: bool,
    pub is_64bit: bool,
    pub vulkan_icds: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct HostMetrics {
    pub ram_used_mib: u64,
    pub ram_total_mib: u64,
    pub swap_used_mib: u64,
    pub swap_total_mib: u64,
    pub gpu_util: Option<u32>,
    pub gpu_temp: Option<u32>,
    pub vram_used_mib: Option<u64>,
    pub vram_total_mib: Option<u64>,
    pub gpu_vendor: &'static str,
}

impl HostInfo {
    pub fn distro_family(&self) -> DistroFamily {
        let id = self.distro_id.to_ascii_lowercase();
        let like = self.distro_like.to_ascii_lowercase();
        if id == "arch" || like.contains("arch") || id == "manjaro" || id == "endeavouros" {
            DistroFamily::Arch
        } else if id == "debian"
            || id == "ubuntu"
            || like.contains("debian")
            || like.contains("ubuntu")
            || id == "linuxmint"
            || id == "pop"
            || id == "kali"
            || id == "zorin"
        {
            DistroFamily::Debian
        } else if id == "fedora" || like.contains("fedora") || id == "rhel" || id == "centos" {
            DistroFamily::Fedora
        } else if id == "opensuse"
            || id == "opensuse-leap"
            || id == "opensuse-tumbleweed"
            || like.contains("suse")
        {
            DistroFamily::Suse
        } else if id == "alpine" {
            DistroFamily::Alpine
        } else {
            DistroFamily::Unknown
        }
    }

    pub fn is_nvidia_rtx(&self) -> bool {
        self.gpu_vendor() == "NVIDIA" && self.gpu.to_ascii_uppercase().contains("RTX")
    }

    pub fn gpu_vendor(&self) -> &'static str {
        let upper = self.gpu.to_ascii_uppercase();
        if upper.contains("NVIDIA") || upper.contains("GEFORCE") || upper.contains("RTX") {
            "NVIDIA"
        } else if upper.contains("AMD") || upper.contains("RADEON") {
            "AMD"
        } else if upper.contains("INTEL") || upper.contains("ARC") {
            "Intel"
        } else {
            "unknown"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistroFamily {
    Arch,
    Debian,
    Fedora,
    Suse,
    Alpine,
    Unknown,
}

impl DistroFamily {
    pub fn install_hint(self, packages: &[&str]) -> String {
        let list = packages.join(" ");
        match self {
            DistroFamily::Arch => format!("sudo pacman -S --needed {list}"),
            DistroFamily::Debian => format!("sudo apt update && sudo apt install {list}"),
            DistroFamily::Fedora => format!("sudo dnf install {list}"),
            DistroFamily::Suse => format!("sudo zypper install {list}"),
            DistroFamily::Alpine => format!("sudo apk add {list}"),
            DistroFamily::Unknown => {
                format!("Install these packages with your package manager: {list}")
            }
        }
    }
}

pub fn probe_host_info() -> HostInfo {
    let mut info = HostInfo {
        os_name: "Linux".into(),
        is_64bit: cfg!(target_pointer_width = "64"),
        cpu_threads: std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1),
        ..Default::default()
    };

    if let Ok(os_rel) = fs::read_to_string("/etc/os-release") {
        for line in os_rel.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim_matches('"');
            match key {
                "PRETTY_NAME" => info.os_name = value.to_owned(),
                "ID" => info.distro_id = value.to_owned(),
                "ID_LIKE" => info.distro_like = value.to_owned(),
                _ => {}
            }
        }
    }
    if let Ok(kernel) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        info.kernel = kernel.trim().to_owned();
    }
    if let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if let Some((key, value)) = line.split_once(':') {
                if key.trim() == "model name" && info.cpu.is_empty() {
                    info.cpu = value.trim().to_owned();
                }
                if key.trim() == "flags" && value.split_whitespace().any(|flag| flag == "avx2") {
                    info.avx2 = true;
                }
            }
        }
    }
    if !info.avx2 && cfg!(target_arch = "x86_64") {
        info.avx2 = std::arch::is_x86_feature_detected!("avx2");
    }

    if let Some(text) = nvidia_query("name,driver_version,memory.total") {
        if let Some([name, driver, memory]) = fields::<3>(&text) {
            if !name.is_empty() && !name.starts_with('[') {
                info.has_nvidia_smi = true;
                info.gpu = name.to_owned();
                info.driver = driver.to_owned();
                if let Ok(mib) = memory.parse::<u64>() {
                    info.vram_total_mib = Some(mib);
                    info.vram = format!("{mib} MiB");
                }
            }
        }
    }

    if info.gpu.is_empty() {
        if let Some((name, vram, driver)) = probe_drm() {
            info.gpu = name;
            info.driver = driver;
            info.vram_total_mib = vram;
            info.vram = vram
                .map(|mib| format!("{mib} MiB"))
                .unwrap_or_else(|| "unknown".into());
        }
    }

    info.vulkan_icds = probe_vulkan_icds();
    info
}

fn probe_drm() -> Option<(String, Option<u64>, String)> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device = entry.path().join("device");
        let Ok(vendor) = fs::read_to_string(device.join("vendor")) else {
            continue;
        };
        let vendor = vendor.trim().to_ascii_lowercase();
        let (label, driver) = match vendor.as_str() {
            "0x10de" => ("NVIDIA GPU", "nvidia"),
            "0x1002" => ("AMD Radeon GPU", "amdgpu"),
            "0x8086" => ("Intel GPU", "i915 / xe"),
            _ => continue,
        };
        let vram = fs::read_to_string(device.join("mem_info_vram_total"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|bytes| bytes / (1024 * 1024));
        return Some((label.to_owned(), vram, driver.to_owned()));
    }
    None
}

pub fn probe_vulkan_icds() -> Vec<String> {
    let mut roots = vec![
        PathBuf::from("/usr/share/vulkan/icd.d"),
        PathBuf::from("/usr/local/share/vulkan/icd.d"),
        PathBuf::from("/etc/vulkan/icd.d"),
    ];
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        roots.push(data.join("vulkan/icd.d"));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/vulkan/icd.d"));
    }
    let mut found = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                if let Some(name) = path.file_stem().and_then(|name| name.to_str()) {
                    let name = name.to_owned();
                    if !found.contains(&name) {
                        found.push(name);
                    }
                }
            }
        }
    }
    found.sort();
    found
}

pub fn sample_host_metrics(has_nvidia_smi: bool) -> HostMetrics {
    let mut metrics = HostMetrics::default();
    if let Ok(mem) = fs::read_to_string("/proc/meminfo") {
        let mut total = None;
        let mut available = None;
        let mut swap_total = None;
        let mut swap_free = None;
        for line in mem.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() == 3 && fields[2] == "kB" {
                match fields[0] {
                    "MemTotal:" => total = fields[1].parse::<u64>().ok(),
                    "MemAvailable:" => available = fields[1].parse::<u64>().ok(),
                    "SwapTotal:" => swap_total = fields[1].parse::<u64>().ok(),
                    "SwapFree:" => swap_free = fields[1].parse::<u64>().ok(),
                    _ => {}
                }
            }
        }
        if let (Some(total), Some(available)) = (total, available) {
            if total >= available {
                metrics.ram_total_mib = total / 1024;
                metrics.ram_used_mib = (total - available) / 1024;
            }
        }
        if let Some(total) = swap_total {
            metrics.swap_total_mib = total / 1024;
            metrics.swap_used_mib = total.saturating_sub(swap_free.unwrap_or(total)) / 1024;
        }
    }

    if has_nvidia_smi {
        if let Some(text) = nvidia_query("utilization.gpu,temperature.gpu,memory.used,memory.total")
        {
            if let Some([util, temp, used, total]) = fields::<4>(&text) {
                metrics.gpu_util = util.parse().ok();
                metrics.gpu_temp = temp.parse().ok();
                metrics.vram_used_mib = used.parse().ok();
                metrics.vram_total_mib = total.parse().ok();
                if metrics.gpu_util.is_some()
                    || metrics.gpu_temp.is_some()
                    || metrics.vram_total_mib.is_some()
                {
                    metrics.gpu_vendor = "NVIDIA";
                }
            }
        }
    }
    if metrics.gpu_vendor.is_empty() {
        sample_amd_metrics(&mut metrics);
    }
    metrics
}

fn fields<const N: usize>(text: &str) -> Option<[&str; N]> {
    text.lines()
        .next()?
        .split(',')
        .map(str::trim)
        .collect::<Vec<_>>()
        .try_into()
        .ok()
}

fn nvidia_query(query: &str) -> Option<String> {
    let mut child = Command::new("nvidia-smi")
        .args([
            "--id=0",
            &format!("--query-gpu={query}"),
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(3000);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let stdout = child.stdout.take()?;
                let mut text = String::new();
                stdout.take(4096).read_to_string(&mut text).ok()?;
                return Some(text);
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn sample_amd_metrics(metrics: &mut HostMetrics) {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device = entry.path().join("device");
        let Ok(vendor) = fs::read_to_string(device.join("vendor")) else {
            continue;
        };
        if vendor.trim() != "0x1002" {
            continue;
        }
        metrics.gpu_util = fs::read_to_string(device.join("gpu_busy_percent"))
            .ok()
            .and_then(|value| value.trim().parse().ok());
        metrics.vram_used_mib = fs::read_to_string(device.join("mem_info_vram_used"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|bytes| bytes / (1024 * 1024));
        metrics.vram_total_mib = fs::read_to_string(device.join("mem_info_vram_total"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|bytes| bytes / (1024 * 1024));
        if let Ok(hwmons) = fs::read_dir(device.join("hwmon")) {
            for hwmon in hwmons.flatten() {
                if let Ok(temp) = fs::read_to_string(hwmon.path().join("temp1_input")) {
                    if let Ok(millidegrees) = temp.trim().parse::<u32>() {
                        metrics.gpu_temp = Some(millidegrees / 1000);
                        break;
                    }
                }
            }
        }
        if metrics.gpu_util.is_some()
            || metrics.gpu_temp.is_some()
            || metrics.vram_total_mib.is_some()
        {
            metrics.gpu_vendor = "AMD";
            break;
        }
    }
}

pub fn tool_present(name: &str) -> bool {
    crate::util::find_in_path(&[name]).is_some()
}

pub fn free_gib(path: &Path) -> Option<u64> {
    crate::util::free_space_gib(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distro_families_cover_the_usual_linux_installers() {
        let mut info = HostInfo {
            distro_id: "arch".into(),
            ..HostInfo::default()
        };
        assert_eq!(info.distro_family(), DistroFamily::Arch);
        info.distro_id = "ubuntu".into();
        assert_eq!(info.distro_family(), DistroFamily::Debian);
        info.distro_id = "fedora".into();
        assert_eq!(info.distro_family(), DistroFamily::Fedora);
        info.distro_id = "nixos".into();
        info.distro_like = "unknown".into();
        assert_eq!(info.distro_family(), DistroFamily::Unknown);
    }
}
