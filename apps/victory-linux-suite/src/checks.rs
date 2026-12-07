use crate::config::{self, Fork, Prefs};
use crate::host::{self, DistroFamily, HostInfo, HostMetrics};
use crate::suite;
use crate::util;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const VKD3D_VERSION: &str = "3.1";
const VKD3D_SHA256: &str = "b85ea8219b71093a3924913dd7aae6172333dc0c069983ed510816d67f02120b";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warn,
    Fail,
    Deferred,
    Skipped,
}

impl Status {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Pass => "✓",
            Self::Warn => "!",
            Self::Fail => "✗",
            Self::Deferred => "…",
            Self::Skipped => "·",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
            Self::Deferred => "WAIT",
            Self::Skipped => "SKIP",
        }
    }

    pub fn needs_attention(self) -> bool {
        matches!(self, Self::Warn | Self::Fail)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Host,
    Runtime,
    VictoryLayer,
    Graphics,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Host => "HOST & SYSTEM",
            Self::Runtime => "WINE RUNTIME",
            Self::VictoryLayer => "VICTORY LAYER",
            Self::Graphics => "GRAPHICS & TELEMETRY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixAction {
    Wineboot,
    WineWin10,
    Wineserver,
    Vkd3d,
    WineVkd3d,
    D3dCompiler,
    DxvkDxgi,
    Dxc,
    Streamline,
    Prepare,
}

impl FixAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wineboot => "Initialize prefix",
            Self::WineWin10 => "Set Windows 10 mode",
            Self::Wineserver => "Stop stale Wine server",
            Self::Vkd3d => "Install VKD3D-Proton",
            Self::WineVkd3d => "Stage Wine vkd3d libraries",
            Self::D3dCompiler => "Stage D3DCompiler 47",
            Self::DxvkDxgi => "Stage DXVK DXGI (swapchain fix)",
            Self::Dxc => "Stage DXC compiler (helper shaders)",
            Self::Streamline => "Install NVIDIA Streamline SDK",
            Self::Prepare => "Translate shaders & compile pipelines",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Fix {
    Auto(FixAction),
    Terminal(String),
    Manual(String),
}

impl Fix {
    pub fn label(&self) -> String {
        match self {
            Self::Auto(action) => action.label().into(),
            Self::Terminal(_) => "Open terminal with package command".into(),
            Self::Manual(text) => text.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub id: &'static str,
    pub group: Group,
    pub title: &'static str,
    pub required: bool,
    pub status: Status,
    pub detail: String,
    pub hint: String,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone)]
pub struct ScarlettPaths {
    pub fork: Fork,
    /// The layer itself: `ScarlettPort-Runtime.exe` or `darner.exe`.
    pub layer_exe: PathBuf,
    pub runtime_dir: PathBuf,
    pub wine: String,
    pub wine_label: String,
    pub prefix: PathBuf,
    pub game_dir: Option<PathBuf>,
    pub game_exe: Option<PathBuf>,
    pub streamline_dir: Option<PathBuf>,
    pub state_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub controls_file: PathBuf,
}

impl ScarlettPaths {
    /// `SCARLETT_HOME`: the folder for the runtime's settings and logs.
    pub fn home_dir(&self) -> PathBuf {
        self.state_dir.join("home")
    }

    /// `SCARLETT_CACHE_DIR`: translated shaders and the pipeline library.
    pub fn cache_dir(&self) -> PathBuf {
        self.state_dir.join("cache")
    }

    /// `SCARLETT_DATA_DIR`: the saves.
    pub fn data_dir(&self) -> PathBuf {
        self.state_dir.join("data")
    }

    /// The runtime's own log file (`spec.log_pattern`), tailed from Linux.
    pub fn layer_log_file(&self) -> PathBuf {
        let pattern = self.fork.spec().log_pattern;
        if let Some((prefix, suffix)) = pattern.split_once('*') {
            if let Ok(entries) = fs::read_dir(&self.logs_dir) {
                let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with(prefix) && name.ends_with(suffix) {
                        if let Ok(meta) = entry.metadata() {
                            if let Ok(mtime) = meta.modified() {
                                if newest.as_ref().is_none_or(|(t, _)| mtime > *t) {
                                    newest = Some((mtime, path));
                                }
                            }
                        }
                    }
                }
                if let Some((_, path)) = newest {
                    return path;
                }
            }
            return self
                .logs_dir
                .join(format!("{prefix}{suffix}").trim_end_matches('-'));
        }
        self.logs_dir.join(pattern)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub pass: usize,
    pub warn: usize,
    pub fail: usize,
    pub deferred: usize,
    pub skipped: usize,
    pub required_fail: usize,
    pub total: usize,
}

impl Summary {
    pub fn attention(&self) -> usize {
        self.warn + self.fail
    }
}

pub fn summary(checks: &[Check]) -> Summary {
    let mut summary = Summary::default();
    for check in checks {
        summary.total += 1;
        match check.status {
            Status::Pass => summary.pass += 1,
            Status::Warn => summary.warn += 1,
            Status::Fail => {
                summary.fail += 1;
                if check.required {
                    summary.required_fail += 1;
                }
            }
            Status::Deferred => summary.deferred += 1,
            Status::Skipped => summary.skipped += 1,
        }
    }
    summary
}

pub fn required_failures(checks: &[Check]) -> Vec<&Check> {
    checks
        .iter()
        .filter(|check| check.required && check.status == Status::Fail)
        .collect()
}

pub fn resolve_paths(prefs: &Prefs) -> ScarlettPaths {
    let (wine, wine_label) = util::detect_wine(&prefs.wine);
    let prefix = if prefs.prefix.trim().is_empty() {
        config::default_prefix()
    } else {
        util::expand_path(&prefs.prefix)
    };
    let (game_dir, game_exe) = resolve_game(prefs);
    let fork = prefs.fork;
    let spec = fork.spec();
    let layer_exe = detect_fork_exe(prefs, fork, game_dir.as_deref());
    let runtime_dir = if spec.runtime_dir_from_exe {
        layer_exe
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| game_dir.clone())
            .unwrap_or_else(|| PathBuf::from("/"))
    } else if !prefs.runtime_dir.trim().is_empty() {
        util::expand_path(&prefs.runtime_dir)
    } else if let Some(parent) = layer_exe.parent() {
        parent.to_path_buf()
    } else {
        util::home_dir()
            .map(|home| home.join("Downloads/scarlett"))
            .unwrap_or_else(|| PathBuf::from("/"))
    };
    let streamline_dir = resolve_streamline(prefs, &runtime_dir);
    let state_dir =
        config::state_root().unwrap_or_else(|| PathBuf::from("/tmp/victory-linux-suite-state"));
    let controls_file = state_dir.join("controls.txt");
    let logs_dir = if let Some(subpath) = spec.logs_location.strip_prefix("appdata_local:") {
        let local_logs = appdata_local_dir(&prefix, subpath);
        // LARP packages also place logs in `<LarpRoot>/logs` (sibling of `bin/`).
        if fork == Fork::Larp {
            let sibling_logs = runtime_dir
                .parent()
                .map(|p| p.join("logs"))
                .filter(|p| p.is_dir());
            sibling_logs.unwrap_or(local_logs)
        } else {
            local_logs
        }
    } else {
        state_dir.join("logs")
    };
    ScarlettPaths {
        fork,
        layer_exe,
        runtime_dir,
        wine,
        wine_label,
        prefix,
        game_dir,
        game_exe,
        streamline_dir,
        state_dir,
        logs_dir,
        controls_file,
    }
}

fn appdata_local_dir(prefix: &Path, subpath: &str) -> PathBuf {
    let users_dir = prefix.join("drive_c/users");
    for user in ["steamuser", &std::env::var("USER").unwrap_or_default()] {
        if user.is_empty() {
            continue;
        }
        let candidate = users_dir.join(user).join("AppData/Local").join(subpath);
        if candidate.is_dir() {
            return candidate;
        }
    }
    users_dir.join("steamuser/AppData/Local").join(subpath)
}

/// Resolve the runtime executable for `fork`.
pub fn detect_fork_exe(prefs: &Prefs, fork: Fork, game_dir: Option<&Path>) -> PathBuf {
    if fork == Fork::ScarlettPort {
        return detect_scarlett_exe(prefs);
    }
    detect_spec_exe(prefs, fork, game_dir)
}

/// Zero-touch first-run fork detection: scans for our forks on disk and selects
/// whichever is ready (preferring ScarlettPort when present, otherwise the first ready fork).
pub fn auto_select_detected_fork(prefs: &mut Prefs) {
    let (game_dir, _) = resolve_game(prefs);
    for fork in Fork::all() {
        let exe = detect_fork_exe(prefs, fork, game_dir.as_deref());
        if exe.is_file() {
            prefs.set_fork_exe(fork, exe.to_string_lossy().into_owned());
            return;
        }
    }
}

fn detect_spec_exe(prefs: &Prefs, fork: Fork, game_dir: Option<&Path>) -> PathBuf {
    let spec = fork.spec();
    let configured = prefs.exe_for(fork);
    if !configured.trim().is_empty() {
        return util::expand_path(configured);
    }
    let env_exe = std::env::var("VICTORY_LINUX_SUITE_EXE").unwrap_or_default();
    if !env_exe.trim().is_empty() {
        let p = util::expand_path(&env_exe);
        if Fork::from_exe_path(&p) == Some(fork) {
            return p;
        }
    }
    if let Some(dir) = game_dir {
        for name in &spec.exe_names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    let primary_exe = spec
        .exe_names
        .first()
        .map(String::as_str)
        .unwrap_or_else(|| fork.exe_name());
    if let Some(home) = util::home_dir() {
        for rel in &spec.search_paths {
            let candidate = home.join(rel);
            if candidate.is_file() {
                return candidate;
            }
        }
        for root in [home.join("Games"), home.join("Downloads")] {
            if let Some(found) = find_file(&root, primary_exe, 3) {
                return found;
            }
        }
    }
    spec.search_paths
        .first()
        .and_then(|rel| util::home_dir().map(|h| h.join(rel)))
        .or_else(|| game_dir.map(|d| d.join(primary_exe)))
        .unwrap_or_else(|| PathBuf::from(primary_exe))
}

/// Resolve `ScarlettPort-Runtime.exe`. `ScarlettPort.exe` is accepted and redirected to its
/// sibling layer.
fn detect_scarlett_exe(prefs: &Prefs) -> PathBuf {
    let env_exe = std::env::var("VICTORY_LINUX_SUITE_EXE").unwrap_or_default();
    for candidate in [prefs.layer_exe.as_str(), env_exe.as_str()] {
        if !candidate.trim().is_empty() {
            return redirect_launcher(&util::expand_path(candidate));
        }
    }
    let from_dir = |dir: &str| -> Option<PathBuf> {
        if dir.trim().is_empty() {
            return None;
        }
        let dir = util::expand_path(dir);
        for name in [
            "ScarlettPort-Runtime.exe",
            "scarlett.exe",
            "ScarlettPort.exe",
        ] {
            let path = dir.join(name);
            if path.is_file() {
                return Some(redirect_launcher(&path));
            }
        }
        None
    };
    if let Some(path) = from_dir(&prefs.runtime_dir) {
        return path;
    }
    if let Some(path) = from_dir(&std::env::var("VICTORY_LINUX_SUITE_DIR").unwrap_or_default()) {
        return path;
    }
    if let Some(home) = util::home_dir() {
        for candidate in [
            home.join("Downloads/scarlett/ScarlettPort-Runtime.exe"),
            home.join("Downloads/scarlett-windows-x64/ScarlettPort-Runtime.exe"),
            home.join("Games/scarlett/ScarlettPort-Runtime.exe"),
            home.join("ScarlettPort-Runtime.exe"),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
        for root in [home.join("Downloads"), home.join("Games")] {
            if let Some(found) = find_file(&root, "ScarlettPort-Runtime.exe", 3) {
                return found;
            }
        }
    }
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .join("ScarlettPort-Runtime.exe");
    if cwd.is_file() {
        return cwd;
    }
    util::home_dir()
        .map(|home| home.join("Downloads/scarlett/ScarlettPort-Runtime.exe"))
        .unwrap_or_default()
}

fn redirect_launcher(path: &Path) -> PathBuf {
    // The Windows launcher `ScarlettPort.exe` is not run on Linux: redirect to the
    // runtime, in the `runtime\` folder beside it (or beside itself).
    let is_launcher = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("ScarlettPort.exe"));
    if is_launcher {
        if let Some(parent) = path.parent() {
            for candidate in [
                parent.join("runtime/ScarlettPort-Runtime.exe"),
                parent.join("ScarlettPort-Runtime.exe"),
                parent.join("scarlett.exe"),
            ] {
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    path.to_path_buf()
}

fn resolve_game(prefs: &Prefs) -> (Option<PathBuf>, Option<PathBuf>) {
    let raw = if prefs.game_dir.trim().is_empty() {
        std::env::var("VICTORY_LINUX_SUITE_GAME").unwrap_or_default()
    } else {
        prefs.game_dir.clone()
    };
    if raw.trim().is_empty() {
        return (None, None);
    }
    let path = util::expand_path(&raw);
    if path.is_file() {
        let exe = if prefs.allow_modded
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            let viper = path.with_extension("viper");
            if viper.is_file() {
                viper
            } else {
                path.clone()
            }
        } else {
            path.clone()
        };
        return (exe.parent().map(Path::to_path_buf), Some(exe));
    }
    if path.is_dir() {
        if prefs.allow_modded {
            if let Some(found) = find_file(&path, "game_scarlett_master.viper", 1) {
                return (Some(path), Some(found));
            }
        }
        if let Some(found) = find_file(&path, "game_scarlett_master.exe", 1) {
            return (Some(path), Some(found));
        }
        let mut exes: Vec<PathBuf> = fs::read_dir(&path)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|candidate| {
                candidate
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.eq_ignore_ascii_case("exe"))
            })
            .collect();
        exes.sort();
        if exes.len() == 1 {
            return (Some(path), exes.pop());
        }
        return (Some(path), None);
    }
    (None, None)
}

fn resolve_streamline(prefs: &Prefs, runtime_dir: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if !prefs.streamline_dir.trim().is_empty() {
        candidates.push(util::expand_path(&prefs.streamline_dir));
    }
    if let Ok(value) = std::env::var("VICTORY_STREAMLINE_DIR") {
        if !value.trim().is_empty() {
            candidates.push(util::expand_path(&value));
        }
    }
    candidates.push(runtime_dir.join("streamline"));
    for candidate in candidates {
        for dir in [candidate.clone(), candidate.join("bin/x64")] {
            if dir.join("sl.interposer.dll").is_file() {
                return Some(dir);
            }
        }
    }
    None
}

fn find_file(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case(name))
        {
            return Some(path);
        }
        if path.is_dir() {
            directories.push(path);
        }
    }
    for directory in directories {
        if let Some(found) = find_file(&directory, name, depth - 1) {
            return Some(found);
        }
    }
    None
}

pub fn config_summary(prefs: &Prefs, paths: &ScarlettPaths) -> Vec<(String, String)> {
    let game = paths
        .game_dir
        .as_ref()
        .map(|path| util::display_path(path))
        .unwrap_or_else(|| "not selected".into());
    let dlss = if prefs.dlss == "off" {
        "off".into()
    } else if paths.streamline_dir.is_some() {
        prefs.dlss.clone()
    } else {
        format!("{} (no Streamline)", prefs.dlss)
    };
    vec![
        (
            "Console".into(),
            if prefs.series_s {
                "Series S"
            } else {
                "Series X"
            }
            .into(),
        ),
        (
            "GPU".into(),
            if prefs.adapter.trim().is_empty() {
                "auto".into()
            } else {
                prefs.adapter.clone()
            },
        ),
        (
            "Picture".into(),
            if prefs.series_s {
                "1280x720 (Series S)".into()
            } else {
                match prefs.resolution.as_str() {
                    "1080to1440" => "1080p upscaled".into(),
                    "4k" => "4K".into(),
                    _ => "1440p native".into(),
                }
            },
        ),
        ("DLSS".into(), dlss),
        (
            "Frame gen".into(),
            if prefs.framegen {
                format!("{}x ({})", prefs.fg_times, prefs.fg_type)
            } else {
                "off".into()
            },
        ),
        (
            "Ray tracing".into(),
            if prefs.ray_tracing { "on" } else { "off" }.into(),
        ),
        ("Game".into(), game),
    ]
}

pub fn run_checks(
    paths: &ScarlettPaths,
    prefs: &Prefs,
    host: &HostInfo,
    metrics: &HostMetrics,
    gamescope: bool,
) -> Vec<Check> {
    let mut checks = Vec::new();
    let family = host.distro_family();
    let ram_gib = metrics.ram_total_mib as f64 / 1024.0;
    let vram_mib = metrics.vram_total_mib.or(host.vram_total_mib).unwrap_or(0);
    let software_icd = |name: &str| {
        name.starts_with("lvp")
            || name.contains("swrast")
            || name.starts_with("dzn")
            || name.starts_with("virtio")
    };
    let hardware_icd = host.vulkan_icds.iter().any(|name| !software_icd(name));
    let missing_tools: Vec<&str> = ["curl", "tar", "zstd", "unzip", "sha256sum"]
        .into_iter()
        .filter(|tool| !host::tool_present(tool))
        .collect();
    let free = host::free_gib(&paths.prefix);
    let win_build = wine_windows_build(&paths.prefix);
    let layer = paths.layer_exe.is_file();
    let vkd3d = paths.runtime_dir.join("d3d12.dll").is_file()
        && paths.runtime_dir.join("d3d12core.dll").is_file();
    let d3dcompiler = paths.runtime_dir.join("d3dcompiler_47.dll").is_file()
        || find_wine_dll(&paths.wine, "d3dcompiler_47.dll").is_some();
    let game_exe = paths.game_exe.is_some();
    let prepared = game_exe && suite::is_prepared(prefs, paths);

    checks.push(simple(
        "arch",
        Group::Host,
        "64-bit Linux",
        true,
        host.is_64bit,
        Status::Pass,
        Status::Fail,
        format!("{} / {}", host.os_name, host.kernel),
        "The layer needs a 64-bit Linux host.",
        None,
    ));
    checks.push(simple(
        "avx2",
        Group::Host,
        "CPU AVX2",
        true,
        host.avx2,
        Status::Pass,
        Status::Fail,
        if host.avx2 {
            format!("{} ({} threads)", host.cpu, host.cpu_threads)
        } else {
            format!("{} has no AVX2 flag", host.cpu)
        },
        "ScarlettPort's layer requires AVX2. A CPU without it cannot run the port.",
        None,
    ));
    checks.push(Check {
        id: "ram",
        group: Group::Host,
        title: "System RAM",
        required: false,
        status: if ram_gib >= 15.0 {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: format!("{ram_gib:.1} GiB total / {} MiB used", metrics.ram_used_mib),
        hint: "16 GB is the minimum; 32 GB is recommended. Close heavy apps before launching."
            .into(),
        fix: None,
    });
    let swap_gib = metrics.swap_total_mib as f64 / 1024.0;
    let memory_gib = ram_gib + swap_gib;
    let zram_only = swap_is_zram_only();
    checks.push(Check {
        id: "swap",
        group: Group::Host,
        title: "RAM + page file",
        required: false,
        status: if memory_gib >= 52.0 {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if memory_gib >= 52.0 {
            format!("{ram_gib:.1} GiB RAM + {swap_gib:.1} GiB swap = {memory_gib:.1} GiB")
        } else if zram_only {
            format!(
                "{ram_gib:.1} GiB RAM + {swap_gib:.1} GiB zram = {memory_gib:.1} GiB (zram is compressed RAM, not extra capacity)"
            )
        } else {
            format!(
                "{ram_gib:.1} GiB RAM + {swap_gib:.1} GiB swap = {memory_gib:.1} GiB; ScarlettPort wants ≥ 52 GiB"
            )
        },
        hint: "The title commits up to about 48 GiB, and the NVIDIA driver fails with NV_ERR_NO_MEMORY when the host runs out, which crashes it at boot (Frame 0). Add a disk swapfile on an SSD (not zram): press Enter and let the terminal run it — it asks for sudo there.".into(),
        fix: if memory_gib >= 52.0 {
            None
        } else {
            Some(Fix::Terminal(swap_install_command()))
        },
    });
    checks.push(Check {
        id: "disk",
        group: Group::Host,
        title: "Free disk space",
        required: false,
        status: match free {
            Some(gib) if gib >= 20 => Status::Pass,
            Some(_) => Status::Warn,
            None => Status::Warn,
        },
        detail: free
            .map(|gib| format!("{gib} GiB free for the prefix and shader cache"))
            .unwrap_or_else(|| "could not read free space".into()),
        hint: "The layer needs roughly 20 GB for its shader cache, pipelines and game data.".into(),
        fix: None,
    });
    checks.push(Check {
        id: "vulkan",
        group: Group::Host,
        title: "Vulkan ICD",
        required: true,
        status: if host.vulkan_icds.is_empty() {
            Status::Fail
        } else if hardware_icd {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if host.vulkan_icds.is_empty() {
            "no Vulkan ICD JSON found".into()
        } else if !hardware_icd {
            format!("software-only Vulkan: {}", host.vulkan_icds.join(", "))
        } else {
            format!(
                "{} ICD(s): {}",
                host.vulkan_icds.len(),
                host.vulkan_icds
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        hint: "Wine's D3D12 layer needs a working Vulkan driver for your GPU.".into(),
        fix: if hardware_icd {
            None
        } else {
            Some(Fix::Terminal(vulkan_install_command(family, host)))
        },
    });
    checks.push(Check {
        id: "tools",
        group: Group::Host,
        title: "Setup tools",
        required: false,
        status: if missing_tools.is_empty() {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if missing_tools.is_empty() {
            "curl, tar, zstd, unzip and sha256sum are available".into()
        } else {
            format!("missing: {}", missing_tools.join(", "))
        },
        hint: "These tools verify and install VKD3D-Proton.".into(),
        fix: if missing_tools.is_empty() {
            None
        } else {
            Some(Fix::Terminal(tools_install_command(family, &missing_tools)))
        },
    });
    checks.push(Check {
        id: "gpu",
        group: Group::Host,
        title: "Direct3D 12 GPU",
        required: false,
        status: if host.gpu.is_empty() {
            Status::Warn
        } else {
            Status::Pass
        },
        detail: if host.gpu.is_empty() {
            "no GPU detected".into()
        } else {
            format!("{} / driver {}", host.gpu, host.driver)
        },
        hint: "ScarlettPort targets a Direct3D 12 card. NVIDIA RTX gets DLSS; AMD and Intel run the Series S profile.".into(),
        fix: None,
    });

    let wine_ok = !paths.wine.is_empty() && util::executable(Path::new(&paths.wine));
    checks.push(Check {
        id: "wine",
        group: Group::Runtime,
        title: "Wine / Proton runtime",
        required: true,
        status: if wine_ok { Status::Pass } else { Status::Fail },
        detail: if wine_ok {
            format!("{} ({})", paths.wine_label, util::display_path(Path::new(&paths.wine)))
        } else {
            "no wine or GE-Proton executable found".into()
        },
        hint: "GE-Proton is recommended for its vkd3d-proton and D3D12 fixes. Use --wine or set VICTORY_LINUX_SUITE_WINE.".into(),
        fix: if wine_ok {
            None
        } else {
            Some(Fix::Terminal(wine_install_command(family)))
        },
    });
    let (view_tree_status, view_tree_detail) = match util::ge_proton_version(&paths.wine_label) {
        Some(release) if release >= GE_PROTON_SHADER_FIX_RELEASE => (
            Status::Pass,
            format!(
                "{} indexes the title's memory views in a tree",
                paths.wine_label
            ),
        ),
        Some(release) if release >= WINE_VIEW_TREE_RELEASE => (
            Status::Warn,
            format!(
                "{} indexes the views in a tree, but 11-15 miscompiles dxbc-spirv shaders; use 11-16 or newer",
                paths.wine_label
            ),
        ),
        Some(_) if wine_ok => (
            Status::Warn,
            format!(
                "{} keeps a process's memory views in a list; the title's map/unmap crawls",
                paths.wine_label
            ),
        ),
        _ => (
            Status::Pass,
            "not a GE-Proton build; the view-tree fix cannot be checked".into(),
        ),
    };
    checks.push(Check {
        id: "wine_viewtree",
        group: Group::Runtime,
        title: "Wine view-tree (wineserver)",
        required: false,
        status: view_tree_status,
        detail: view_tree_detail,
        hint: "The title keeps tens of thousands of 64 KiB views mapped and maps or unmaps about a thousand a second; an older wineserver walks the whole list on every call while the client holds Wine's memory lock, so frames take seconds. GE-Proton 11-16 or later is recommended: it indexes the views in a tree and carries the dxbc-spirv shader fix that 11-15 lacks. Get it from GloriousEggroll/proton-ge-custom.".into(),
        fix: None,
    });
    let prefix_ready =
        paths.prefix.join("system.reg").is_file() && paths.prefix.join("drive_c/windows").is_dir();
    let expected_server = util::sibling_wine_tool(&paths.wine, "wineserver");
    let default_prefix = util::home_dir()
        .map(|home| home.join(".wine"))
        .unwrap_or_default();
    let relevant_servers: Vec<util::ProcessInfo> = util::processes_named("wineserver")
        .into_iter()
        .filter(|server| {
            let prefix = server.prefix.as_deref().unwrap_or(&default_prefix);
            util::same_path(prefix, &paths.prefix)
        })
        .collect();
    let mismatched_servers: Vec<&util::ProcessInfo> = relevant_servers
        .iter()
        .filter(|server| {
            expected_server
                .as_ref()
                .is_none_or(|expected| !util::same_path(&server.exe, expected))
        })
        .collect();
    checks.push(Check {
        id: "wine_server",
        group: Group::Runtime,
        title: "Wine server",
        required: true,
        status: if mismatched_servers.is_empty() {
            Status::Pass
        } else {
            Status::Fail
        },
        detail: if relevant_servers.is_empty() {
            "no wineserver is running for this prefix".into()
        } else if mismatched_servers.is_empty() {
            format!(
                "PID {} matches {}",
                relevant_servers[0].pid,
                util::display_path(&relevant_servers[0].exe)
            )
        } else {
            format!(
                "PID {}: {} (expected {})",
                mismatched_servers[0].pid,
                util::display_path(&mismatched_servers[0].exe),
                expected_server
                    .as_deref()
                    .map(util::display_path)
                    .unwrap_or_else(|| "a wineserver beside the selected wine".into())
            )
        },
        hint: "A wineserver from another Wine build is holding this prefix. Old launchers or a system Wine session can cause this. Stop it, then relaunch with the selected runtime.".into(),
        fix: if mismatched_servers.is_empty() {
            None
        } else {
            Some(Fix::Auto(FixAction::Wineserver))
        },
    });
    checks.push(Check {
        id: "prefix",
        group: Group::Runtime,
        title: "Wine prefix",
        required: true,
        status: if prefix_ready {
            Status::Pass
        } else {
            Status::Fail
        },
        detail: if prefix_ready {
            util::display_path(&paths.prefix)
        } else {
            format!("{} is not initialized", util::display_path(&paths.prefix))
        },
        hint: "The prefix holds the Windows registry and the vkd3d libraries. It is created once with wineboot.".into(),
        fix: if prefix_ready {
            None
        } else {
            Some(Fix::Auto(FixAction::Wineboot))
        },
    });
    let wow64 = paths.prefix.join("drive_c/windows/syswow64").is_dir();
    checks.push(Check {
        id: "prefix_arch",
        group: Group::Runtime,
        title: "64-bit prefix",
        required: false,
        status: if wow64 {
            Status::Pass
        } else if prefix_ready {
            Status::Warn
        } else {
            Status::Deferred
        },
        detail: if wow64 {
            "win64 prefix".into()
        } else if prefix_ready {
            "prefix has no syswow64 (32-bit or incomplete)".into()
        } else {
            "not created yet".into()
        },
        hint: "The layer needs a win64 prefix. If this one is 32-bit, remove it and recreate it with WINEARCH=win64.".into(),
        fix: None,
    });
    // GE-Proton's builtin wined3d.dll/dxgi.dll load libvkd3d-*.dll. Proton's
    // own prefix ships them in system32/syswow64, but a prefix created by
    // another Wine build (for example system Wine) does not, so the layer
    // fails with STATUS_DLL_NOT_FOUND (c0000135). Stage them from the runtime.
    let vkd3d_source = if prefix_ready {
        runtime_vkd3d_source(&paths.wine, "system32")
    } else {
        None
    };
    let vkd3d_missing = if prefix_ready {
        prefix_vkd3d_missing(&paths.prefix)
    } else {
        Vec::new()
    };
    checks.push(Check {
        id: "wine_vkd3d",
        group: Group::Runtime,
        title: "Wine vkd3d libraries",
        required: vkd3d_source.is_some() && !vkd3d_missing.is_empty(),
        status: if !prefix_ready {
            Status::Deferred
        } else if vkd3d_source.is_none() || vkd3d_missing.is_empty() {
            Status::Pass
        } else {
            Status::Fail
        },
        detail: if !prefix_ready {
            "not created yet".into()
        } else if vkd3d_source.is_none() {
            "the selected runtime does not ship libvkd3d".into()
        } else if vkd3d_missing.is_empty() {
            "libvkd3d staged in the prefix".into()
        } else {
            format!("missing in system32: {}", vkd3d_missing.join(", "))
        },
        hint: "GE-Proton's wined3d.dll and dxgi.dll need libvkd3d-*.dll. A prefix made by another Wine build lacks them, so the layer exits with c0000135. They are copied from the selected runtime.".into(),
        fix: if vkd3d_source.is_some() && !vkd3d_missing.is_empty() {
            Some(Fix::Auto(FixAction::WineVkd3d))
        } else {
            None
        },
    });
    checks.push(Check {
        id: "winver",
        group: Group::Runtime,
        title: "Windows 10 mode",
        required: true,
        status: match win_build {
            Some(build) if build >= 19_041 => Status::Pass,
            Some(_) => Status::Fail,
            None => Status::Warn,
        },
        detail: win_build
            .map(|build| format!("reported Windows build {build}"))
            .unwrap_or_else(|| "prefix does not report a Windows build".into()),
        hint:
            "The layer expects Windows 10 or newer; Wine's default Windows version can be too old."
                .into(),
        fix: if win_build.is_some_and(|build| build >= 19_041) {
            None
        } else {
            Some(Fix::Auto(FixAction::WineWin10))
        },
    });
    if gamescope {
        let present = util::find_in_path(&["gamescope"]).is_some();
        checks.push(Check {
            id: "gamescope",
            group: Group::Runtime,
            title: "Gamescope",
            required: false,
            status: if present { Status::Pass } else { Status::Warn },
            detail: if present {
                "gamescope found on PATH".into()
            } else {
                "enabled but not installed".into()
            },
            hint:
                "Gamescope is optional. It gives the layer a dedicated compositor and FSR scaling."
                    .into(),
            fix: if present {
                None
            } else {
                Some(Fix::Terminal(gamescope_install_command(family)))
            },
        });
    }

    let fork_spec = paths.fork.spec();
    let layer_title = if paths.fork == Fork::ScarlettPort {
        "ScarlettPort layer"
    } else if paths.fork == Fork::Darner {
        "Darner layer"
    } else if paths.fork == Fork::Larp {
        "LARP layer"
    } else {
        "Compatibility layer"
    };
    let layer_hint = fork_spec.install_hint;
    let layer_fix_hint = if fork_spec.fix_hint.is_empty() {
        format!("Pick {} with [F] → [O] or [O].", paths.fork.exe_name())
    } else {
        fork_spec.fix_hint
    };
    checks.push(Check {
        id: "layer",
        group: Group::VictoryLayer,
        title: layer_title,
        required: true,
        status: if layer { Status::Pass } else { Status::Fail },
        detail: if layer {
            util::display_path(&paths.layer_exe)
        } else {
            format!(
                "{} not found at {}",
                paths.fork.exe_name(),
                util::display_path(&paths.layer_exe)
            )
        },
        hint: layer_hint,
        fix: if layer {
            None
        } else {
            Some(Fix::Manual(layer_fix_hint))
        },
    });
    checks.push(Check {
        id: "game",
        group: Group::VictoryLayer,
        title: "Game build",
        required: false,
        status: if game_exe { Status::Pass } else { Status::Warn },
        detail: match (&paths.game_dir, &paths.game_exe) {
            (_, Some(exe)) => util::display_path(exe),
            (Some(dir), None) => format!(
                "{} exists but the title's main executable was not found",
                util::display_path(dir)
            ),
            (None, None) => "no game folder selected".into(),
        },
        hint: "Point the console at your own Xbox Series dump; set it with [I] → Game folder, or with [G] in the Loadout.".into(),
        fix: None,
    });
    checks.push(Check {
        id: "vkd3d",
        group: Group::VictoryLayer,
        title: "VKD3D-Proton",
        required: layer,
        status: if !layer {
            Status::Deferred
        } else if vkd3d {
            Status::Pass
        } else {
            Status::Fail
        },
        detail: if !layer {
            "waiting for the ScarlettPort layer".into()
        } else if vkd3d {
            format!("D3D12 DLLs {VKD3D_VERSION} staged beside the layer")
        } else {
            "d3d12.dll and d3d12core.dll are missing beside ScarlettPort-Runtime.exe".into()
        },
        hint: "Wine needs VKD3D-Proton to translate Direct3D 12 to Vulkan. The verified upstream archive is downloaded and hash-checked. The layer's bundled D3D12 folder is for Windows and is overridden under Wine.".into(),
        fix: if layer && !vkd3d {
            Some(Fix::Auto(FixAction::Vkd3d))
        } else {
            None
        },
    });
    checks.push(Check {
        id: "d3dcompiler",
        group: Group::VictoryLayer,
        title: "D3DCompiler 47",
        required: false,
        status: if !layer {
            Status::Deferred
        } else if d3dcompiler {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if !layer {
            "waiting for the ScarlettPort layer".into()
        } else if d3dcompiler {
            "d3dcompiler_47.dll is available (beside the layer or from the runtime)".into()
        } else {
            "d3dcompiler_47.dll is missing; Wine's builtin will be used".into()
        },
        hint: "The layer loads d3dcompiler_47.dll. Copy it beside ScarlettPort-Runtime.exe if the layer insists on the native DLL; [Enter] stages it from the selected runtime.".into(),
        fix: if layer && !d3dcompiler {
            Some(Fix::Auto(FixAction::D3dCompiler))
        } else {
            None
        },
    });
    let dxgi = paths.runtime_dir.join("dxgi.dll").is_file();
    checks.push(Check {
        id: "dxgi",
        group: Group::VictoryLayer,
        title: "DXVK DXGI (swapchain)",
        required: false,
        status: if !layer {
            Status::Deferred
        } else if dxgi {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if !layer {
            "waiting for the ScarlettPort runtime".into()
        } else if dxgi {
            "DXVK's dxgi.dll staged beside the runtime (WINEDLLOVERRIDES dxgi=n)".into()
        } else {
            "DXVK's dxgi.dll not staged; Wine's builtin dxgi crashes in libvkd3d-1 on this title's swapchain".into()
        },
        hint: "Wine's builtin dxgi builds the D3D12 swapchain through libvkd3d-1, which goes into an access violation (0xc0000005) right after the first frame. DXVK's dxgi (from the selected Proton: files/lib/wine/dxvk/x86_64-windows/dxgi.dll) fixes it; the runner then sets dxgi=n.".into(),
        fix: if layer && !dxgi {
            Some(Fix::Auto(FixAction::DxvkDxgi))
        } else {
            None
        },
    });
    let dxc = paths.runtime_dir.join("dxcompiler.dll").is_file();
    checks.push(Check {
        id: "dxc",
        group: Group::VictoryLayer,
        title: "DXC compiler (helpers)",
        required: false,
        status: if !layer {
            Status::Deferred
        } else if dxc {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if !layer {
            "waiting for the ScarlettPort runtime".into()
        } else if dxc {
            "dxcompiler.dll staged beside the runtime (the helper shaders compile via DXC)".into()
        } else {
            "no dxcompiler.dll; the runtime's compose/helper shaders are off and the picture stays black".into()
        },
        hint: "The runtime builds a few helper shaders (the two-plane composer among them) with DXC; Wine's builtin HLSL compiler refuses them. [Enter] copies a 64-bit dxcompiler.dll (and dxil.dll) found on the PC beside the runtime; without it the picture is black even though frames are drawn.".into(),
        fix: if layer && !dxc {
            Some(Fix::Auto(FixAction::Dxc))
        } else {
            None
        },
    });
    checks.push(Check {
        id: "shaders",
        group: Group::VictoryLayer,
        title: "Shaders & pipelines",
        required: false,
        status: if !game_exe {
            Status::Skipped
        } else if prepared {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if !game_exe {
            "select the title's folder first".into()
        } else if prepared {
            "prepared for this layer, game and switch set".into()
        } else {
            "not prepared yet; the first run compiles while playing".into()
        },
        hint: "Translating shaders and compiling pipelines once avoids the first-run stutter. [Enter] runs it now; [P] does it as part of Prepare all.".into(),
        fix: if game_exe && !prepared {
            Some(Fix::Auto(FixAction::Prepare))
        } else {
            None
        },
    });
    checks.push(Check {
        id: "vram",
        group: Group::Graphics,
        title: "Video memory",
        required: false,
        status: if vram_mib >= 8192 {
            Status::Pass
        } else {
            Status::Warn
        },
        detail: if vram_mib > 0 {
            format!("{vram_mib} MiB detected")
        } else {
            "VRAM size not reported".into()
        },
        hint:
            "8 GB is the practical target. Under 8 GB use the Series S profile and expect slower streaming."
                .into(),
        fix: None,
    });
    if host.is_nvidia_rtx() {
        let dlss_ready = paths
            .streamline_dir
            .as_ref()
            .is_some_and(|dir| dir.join("sl.interposer.dll").is_file());
        let (status, detail) = if prefs.dlss == "off" {
            (
                Status::Pass,
                "DLSS is off in the ScarlettPort settings".into(),
            )
        } else if dlss_ready {
            (
                Status::Pass,
                format!(
                    "Streamline found in {}",
                    util::display_path(paths.streamline_dir.as_ref().unwrap())
                ),
            )
        } else {
            (
                Status::Warn,
                "Streamline SDK not found; DLSS stays off".to_string(),
            )
        };
        checks.push(Check {
            id: "streamline",
            group: Group::Graphics,
            title: "NVIDIA DLSS / Streamline",
            required: false,
            status,
            detail,
            hint: "Optional: this never blocks a launch — without Streamline the game starts with DLSS and Frame Generation off. Press [Enter] to download and install Streamline v2.14.16 beside ScarlettPort, or point --streamline-dir (or [I]) at a folder with sl.interposer.dll.".into(),
            fix: if !dlss_ready {
                Some(Fix::Auto(FixAction::Streamline))
            } else {
                None
            },
        });
    }
    checks
}

#[allow(clippy::too_many_arguments)]
fn simple(
    id: &'static str,
    group: Group,
    title: &'static str,
    required: bool,
    ok: bool,
    pass: Status,
    fail: Status,
    detail: String,
    hint: &str,
    fix: Option<Fix>,
) -> Check {
    Check {
        id,
        group,
        title,
        required,
        status: if ok { pass } else { fail },
        detail,
        hint: hint.into(),
        fix: if ok { None } else { fix },
    }
}

fn tools_install_command(family: DistroFamily, missing: &[&str]) -> String {
    let mut packages = Vec::new();
    for tool in missing {
        let package = match (*tool, family) {
            ("sha256sum", _) => "coreutils",
            (_, DistroFamily::Debian) if *tool == "zstd" => "zstd",
            (_, DistroFamily::Debian) if *tool == "curl" => "curl",
            (_, DistroFamily::Debian) if *tool == "unzip" => "unzip",
            (_, DistroFamily::Debian) if *tool == "tar" => "tar",
            (_, DistroFamily::Fedora) if *tool == "sha256sum" => "coreutils",
            (_, DistroFamily::Suse) if *tool == "sha256sum" => "coreutils",
            _ => *tool,
        };
        if !packages.contains(&package) {
            packages.push(package);
        }
    }
    family.install_hint(&packages)
}

fn wine_install_command(family: DistroFamily) -> String {
    match family {
        DistroFamily::Debian => "sudo apt update && sudo apt install wine64 wine32".into(),
        DistroFamily::Fedora => "sudo dnf install wine".into(),
        DistroFamily::Suse => "sudo zypper install wine".into(),
        DistroFamily::Alpine => "sudo apk add wine".into(),
        _ => family.install_hint(&["wine", "wine-mono", "wine-gecko"]),
    }
}

/// GE-Proton 11-15 is the first release whose wineserver keeps a process's memory views in a
/// tree, so map/unmap no longer walk the whole list while the client holds Wine's memory lock.
const WINE_VIEW_TREE_RELEASE: (u32, u32) = (11, 15);

/// 11-15 also introduced a dxbc-spirv shader miscompile (`#1044`) that 11-16 fixes, so 11-16 is
/// the first release that is safe to recommend.
const GE_PROTON_SHADER_FIX_RELEASE: (u32, u32) = (11, 16);

/// A shell one-liner that adds a 40 GiB disk swapfile (btrfs-aware) and enables it, so a
/// shortfall of RAM + page file can be fixed from the Environment tab. Runs in a terminal,
/// where sudo can prompt.
fn swap_install_command() -> String {
    r#"sudo bash -c 'set -e; F=/home/swapfile; G=40; if [ ! -f "$F" ]; then if findmnt -no FSTYPE /home 2>/dev/null | grep -q btrfs && command -v btrfs >/dev/null 2>&1; then btrfs filesystem mkswapfile --size ${G}g "$F"; else truncate -s 0 "$F"; chattr +C "$F" 2>/dev/null || true; dd if=/dev/zero of="$F" bs=1M count=$((G*1024)) status=progress; chmod 600 "$F"; mkswap "$F"; fi; fi; swapon "$F" 2>/dev/null || true; grep -qF "$F" /etc/fstab || echo "$F none swap sw 0 0" >> /etc/fstab; free -h; swapon --show'"#
        .into()
}

/// True when the only swap is zram. zram is compressed RAM, so it is not the extra capacity
/// the title needs (it does not raise the host's commit limit).
fn swap_is_zram_only() -> bool {
    let Ok(text) = fs::read_to_string("/proc/swaps") else {
        return false;
    };
    let mut any = false;
    for line in text.lines().skip(1) {
        if let Some(device) = line.split_whitespace().next() {
            if device.is_empty() {
                continue;
            }
            any = true;
            if !device.starts_with("/dev/zram") {
                return false;
            }
        }
    }
    any
}

fn gamescope_install_command(family: DistroFamily) -> String {
    match family {
        DistroFamily::Debian => "sudo apt install gamescope".into(),
        DistroFamily::Fedora => "sudo dnf install gamescope".into(),
        _ => family.install_hint(&["gamescope"]),
    }
}

fn vulkan_install_command(family: DistroFamily, host: &HostInfo) -> String {
    match host.gpu_vendor() {
        "NVIDIA" => match family {
            DistroFamily::Arch => "sudo pacman -S --needed nvidia-utils vulkan-icd-loader".into(),
            DistroFamily::Debian => "sudo apt install nvidia-driver libvulkan1".into(),
            DistroFamily::Fedora => "sudo dnf install akmod-nvidia vulkan-loader".into(),
            DistroFamily::Suse => "sudo zypper install nvidia-video-G06 vulkan-loader".into(),
            _ => family.install_hint(&["vulkan-icd-loader", "nvidia-driver"]),
        },
        "AMD" => match family {
            DistroFamily::Arch => {
                "sudo pacman -S --needed vulkan-radeon lib32-vulkan-radeon vulkan-icd-loader".into()
            }
            DistroFamily::Debian => "sudo apt install mesa-vulkan-drivers libvulkan1".into(),
            DistroFamily::Fedora => "sudo dnf install mesa-vulkan-drivers vulkan-loader".into(),
            DistroFamily::Suse => "sudo zypper install Mesa-libvulkan-devel vulkan-loader".into(),
            _ => family.install_hint(&["mesa-vulkan-drivers", "vulkan-loader"]),
        },
        "Intel" => family.install_hint(&["vulkan-intel", "vulkan-loader"]),
        _ => family.install_hint(&["vulkan-icd-loader", "mesa-vulkan-drivers"]),
    }
}

pub fn wine_windows_build(prefix: &Path) -> Option<u32> {
    let registry = fs::read_to_string(prefix.join("system.reg")).ok()?;
    let section = registry
        .split_once(r"[Software\\Microsoft\\Windows NT\\CurrentVersion]")?
        .1;
    section
        .lines()
        .skip_while(|line| line.is_empty())
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            line.strip_prefix("\"CurrentBuild\"=\"")
                .and_then(|value| value.strip_suffix('"'))
                .and_then(|value| value.parse().ok())
        })
}

/// Find a DLL shipped by the selected Wine/Proton runtime.
fn find_wine_dll(wine: &str, name: &str) -> Option<PathBuf> {
    if wine.trim().is_empty() {
        return None;
    }
    let wine = Path::new(wine);
    if let Some(root) = wine.parent().and_then(Path::parent) {
        for candidate in [
            root.join("lib/wine/x86_64-windows").join(name),
            root.join("share/default_pfx/drive_c/windows/system32")
                .join(name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for base in ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu"] {
        let candidate = Path::new(base).join("wine/x86_64-windows").join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Wine's wined3d/dxgi load these three DLLs. GE-Proton keeps them outside the
/// normal builtin directory, so a prefix it did not create can be missing them.
const VKD3D_RUNTIME_DLLS: [&str; 3] = [
    "libvkd3d-1.dll",
    "libvkd3d-shader-1.dll",
    "libvkd3d-utils-1.dll",
];

/// Where the selected Wine runtime keeps libvkd3d for a prefix architecture
/// (`system32` for the 64-bit side, `syswow64` for the 32-bit side).
fn runtime_vkd3d_source(wine: &str, windows_arch: &str) -> Option<PathBuf> {
    if wine.trim().is_empty() {
        return None;
    }
    let lib_arch = if windows_arch == "system32" {
        "x86_64-windows"
    } else {
        "i386-windows"
    };
    let wine = Path::new(wine);
    let root = wine.parent()?.parent()?;
    [
        root.join("lib/vkd3d").join(lib_arch),
        root.join("share/default_pfx/drive_c/windows")
            .join(windows_arch),
    ]
    .into_iter()
    .find(|candidate| {
        VKD3D_RUNTIME_DLLS
            .iter()
            .all(|dll| candidate.join(dll).is_file())
    })
}

/// libvkd3d DLLs missing from the prefix's system32 (what the 64-bit game loads).
fn prefix_vkd3d_missing(prefix: &Path) -> Vec<&'static str> {
    let dir = prefix.join("drive_c/windows/system32");
    VKD3D_RUNTIME_DLLS
        .iter()
        .copied()
        .filter(|dll| !dir.join(dll).is_file())
        .collect()
}

pub fn prepare_all(
    paths: &ScarlettPaths,
    prefs: &Prefs,
    host: &HostInfo,
    metrics: &HostMetrics,
    gamescope: bool,
    progress: &mut dyn FnMut(String),
) -> (Vec<String>, Vec<Check>) {
    let mut log = Vec::new();
    let mut say = |message: String| {
        log.push(message.clone());
        progress(message);
    };
    let initial = run_checks(paths, prefs, host, metrics, gamescope);
    if initial
        .iter()
        .any(|check| check.id == "wine" && check.status == Status::Fail)
    {
        say("Wine/Proton is missing, so the prefix and the layer cannot be prepared.".into());
        return (log, initial);
    }
    for (id, action) in [
        ("wine_server", FixAction::Wineserver),
        ("prefix", FixAction::Wineboot),
        ("wine_vkd3d", FixAction::WineVkd3d),
        ("winver", FixAction::WineWin10),
        ("vkd3d", FixAction::Vkd3d),
        ("d3dcompiler", FixAction::D3dCompiler),
        ("dxgi", FixAction::DxvkDxgi),
        ("dxc", FixAction::Dxc),
        ("streamline", FixAction::Streamline),
        ("shaders", FixAction::Prepare),
    ] {
        let current = run_checks(paths, prefs, host, metrics, gamescope);
        let Some(check) = current.iter().find(|check| check.id == id) else {
            continue;
        };
        let should_run = match &check.fix {
            Some(Fix::Auto(fix)) if *fix == action => check.status.needs_attention(),
            _ => false,
        };
        if !should_run {
            continue;
        }
        say(format!("{}…", action.label()));
        match run_fix(action, paths, prefs, host, &mut say) {
            Ok(message) => say(message),
            Err(error) => say(format!("{} failed: {error}", action.label())),
        }
    }
    let final_checks = run_checks(paths, prefs, host, metrics, gamescope);
    (log, final_checks)
}

pub fn run_fix(
    action: FixAction,
    paths: &ScarlettPaths,
    prefs: &Prefs,
    _host: &HostInfo,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    match action {
        FixAction::Wineboot => fix_wineboot(paths, progress),
        FixAction::WineWin10 => fix_wine_win10(paths),
        FixAction::Wineserver => fix_wineserver(paths, progress),
        FixAction::Vkd3d => fix_vkd3d(paths, progress),
        FixAction::WineVkd3d => fix_wine_vkd3d(paths, progress),
        FixAction::D3dCompiler => fix_d3dcompiler(paths),
        FixAction::DxvkDxgi => fix_dxvk_dxgi(paths),
        FixAction::Dxc => fix_dxc(paths),
        FixAction::Streamline => fix_streamline(paths, progress),
        FixAction::Prepare => {
            suite::ensure_controls(paths)?;
            suite::prepare(prefs, paths, progress)
        }
    }
}

fn wine_command(paths: &ScarlettPaths) -> Result<Command, String> {
    if paths.wine.trim().is_empty() || !util::executable(Path::new(&paths.wine)) {
        return Err("Wine/Proton is not executable".into());
    }
    let mut command = Command::new(&paths.wine);
    command.env("WINEPREFIX", &paths.prefix);
    util::configure_wine_environment(&mut command, &paths.wine);
    if std::env::var_os("WINEDEBUG").is_none() {
        command.env("WINEDEBUG", "-fixme");
    }
    Ok(command)
}

fn run_with_timeout(mut command: Command, seconds: u64, label: &str) -> Result<ExitStatus, String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {label}: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{label} timed out after {seconds}s"));
            }
            Err(error) => return Err(format!("{label}: {error}")),
        }
    }
}

fn fix_wineboot(paths: &ScarlettPaths, progress: &mut dyn FnMut(String)) -> Result<String, String> {
    fs::create_dir_all(&paths.prefix)
        .map_err(|error| format!("cannot create {}: {error}", paths.prefix.display()))?;
    progress(format!(
        "Running wineboot in {}",
        util::display_path(&paths.prefix)
    ));
    let mut command = wine_command(paths)?;
    if !paths.prefix.join("system.reg").is_file() {
        command.env("WINEARCH", "win64");
    }
    if std::env::var_os("WINEDLLOVERRIDES").is_none() {
        // Suppress the Mono/Gecko install dialogs during an unattended bootstrap.
        command.env("WINEDLLOVERRIDES", "mscoree,mshtml=");
    }
    command.arg("wineboot").arg("-u");
    let status = run_with_timeout(command, 240, "wineboot")?;
    if !status.success() {
        return Err(format!("wineboot exited with {status}"));
    }
    if !paths.prefix.join("system.reg").is_file() {
        return Err("wineboot finished but system.reg is missing".into());
    }
    Ok(format!(
        "Prefix initialized at {}",
        util::display_path(&paths.prefix)
    ))
}

fn fix_wine_win10(paths: &ScarlettPaths) -> Result<String, String> {
    let mut command = wine_command(paths)?;
    command
        .arg("reg")
        .arg("add")
        .arg(r"HKCU\Software\Wine")
        .arg("/v")
        .arg("Version")
        .arg("/d")
        .arg("win10")
        .arg("/f");
    let status = run_with_timeout(command, 60, "wine reg")?;
    if !status.success() {
        return Err(format!("wine reg exited with {status}"));
    }
    let mut command = wine_command(paths)?;
    command.arg("wineboot").arg("-u");
    let status = run_with_timeout(command, 180, "wineboot (Windows 10 mode)")?;
    if !status.success() {
        return Err(format!("wineboot exited with {status}"));
    }
    Ok("Wine reports Windows 10 mode".into())
}

fn fix_wineserver(
    paths: &ScarlettPaths,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    let expected = util::sibling_wine_tool(&paths.wine, "wineserver");
    let default_prefix = util::home_dir()
        .map(|home| home.join(".wine"))
        .unwrap_or_default();
    let servers: Vec<util::ProcessInfo> = util::processes_named("wineserver")
        .into_iter()
        .filter(|server| {
            let prefix = server.prefix.as_deref().unwrap_or(&default_prefix);
            util::same_path(prefix, &paths.prefix)
        })
        .filter(|server| {
            expected
                .as_ref()
                .is_none_or(|expected| !util::same_path(&server.exe, expected))
        })
        .collect();
    if servers.is_empty() {
        return Ok("No stale wineserver is running for this prefix".into());
    }
    for server in &servers {
        progress(format!(
            "Stopping stale wineserver PID {} ({})",
            server.pid,
            util::display_path(&server.exe)
        ));
        unsafe { libc::kill(server.pid as libc::pid_t, libc::SIGTERM) };
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let remaining: Vec<u32> = util::processes_named("wineserver")
            .into_iter()
            .filter(|server| servers.iter().any(|old| old.pid == server.pid))
            .map(|server| server.pid)
            .collect();
        if remaining.is_empty() || Instant::now() >= deadline {
            for pid in remaining {
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    std::thread::sleep(Duration::from_millis(300));
    Ok(format!(
        "Stopped {} stale Wine server(s). The next launch starts a matching wineserver.",
        servers.len()
    ))
}

fn fix_vkd3d(paths: &ScarlettPaths, progress: &mut dyn FnMut(String)) -> Result<String, String> {
    if !paths.layer_exe.is_file() {
        return Err("the ScarlettPort layer is missing; unpack the release first".into());
    }
    let cache =
        util::cache_dir("victory-linux-suite/vkd3d").ok_or("cannot resolve cache directory")?;
    let archive = cache.join(format!("vkd3d-proton-{VKD3D_VERSION}.tar.zst"));
    let url = format!(
        "https://github.com/HansKristian-Work/vkd3d-proton/releases/download/v{VKD3D_VERSION}/vkd3d-proton-{VKD3D_VERSION}.tar.zst"
    );
    progress(format!("Downloading VKD3D-Proton {VKD3D_VERSION}…"));
    util::download(&url, &archive, "VKD3D-Proton")?;
    let digest = util::sha256_file(&archive)?;
    if digest != VKD3D_SHA256 {
        let _ = fs::remove_file(&archive);
        return Err(format!("VKD3D-Proton SHA-256 mismatch: {digest}"));
    }
    let extract_dir = cache.join(format!("vkd3d-{VKD3D_VERSION}"));
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir).map_err(|error| error.to_string())?;
    progress("Extracting the verified VKD3D-Proton archive…".into());
    let mut command = Command::new("tar");
    command
        .arg("--zstd")
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&extract_dir);
    let status = run_with_timeout(command, 120, "tar --zstd")?;
    if !status.success() {
        return Err(format!("tar --zstd exited with {status}"));
    }
    let source = extract_dir.join(format!("vkd3d-proton-{VKD3D_VERSION}/x64"));
    for dll in ["d3d12.dll", "d3d12core.dll"] {
        let from = source.join(dll);
        if !from.is_file() {
            return Err(format!("{} is missing from the archive", from.display()));
        }
        let to = paths.runtime_dir.join(dll);
        fs::copy(&from, &to).map_err(|error| format!("cannot copy {}: {error}", from.display()))?;
        let mut permissions = fs::metadata(&to)
            .map_err(|error| error.to_string())?
            .permissions();
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
        fs::set_permissions(&to, permissions).map_err(|error| error.to_string())?;
    }
    Ok(format!(
        "Installed VKD3D-Proton {VKD3D_VERSION} beside the ScarlettPort layer"
    ))
}

fn fix_streamline(
    paths: &ScarlettPaths,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    const STREAMLINE_VERSION: &str = "2.14.16";
    if !paths.layer_exe.is_file() {
        return Err("the ScarlettPort layer is missing; unpack the release first".into());
    }
    if util::find_in_path(&["unzip"]).is_none() {
        return Err("`unzip` is missing from PATH; install unzip first".into());
    }
    let cache = util::cache_dir("victory-linux-suite/streamline")
        .ok_or("cannot resolve cache directory")?;
    let archive = cache.join(format!("streamline-sdk-v{STREAMLINE_VERSION}.zip"));
    let url = format!(
        "https://github.com/NVIDIA-RTX/Streamline/releases/download/v{STREAMLINE_VERSION}/streamline-sdk-v{STREAMLINE_VERSION}.zip"
    );
    progress(format!(
        "Downloading NVIDIA Streamline {STREAMLINE_VERSION}…"
    ));
    util::download(&url, &archive, "NVIDIA Streamline SDK")?;
    let dest = paths.runtime_dir.join("streamline");
    fs::create_dir_all(&dest).map_err(|error| error.to_string())?;
    progress("Extracting NVIDIA Streamline SDK…".into());
    let mut command = Command::new("unzip");
    command
        .arg("-q")
        .arg("-o")
        .arg(&archive)
        .arg("-d")
        .arg(&dest);
    let status = run_with_timeout(command, 120, "unzip")?;
    if !status.success() {
        return Err(format!("unzip exited with {status}"));
    }
    if !dest.join("bin/x64/sl.interposer.dll").is_file()
        && !dest.join("sl.interposer.dll").is_file()
    {
        return Err("sl.interposer.dll is missing after extracting Streamline".into());
    }
    Ok(format!(
        "Installed NVIDIA Streamline {STREAMLINE_VERSION} in {}",
        util::display_path(&dest)
    ))
}

fn fix_d3dcompiler(paths: &ScarlettPaths) -> Result<String, String> {
    if !paths.runtime_dir.is_dir() {
        return Err("the ScarlettPort folder does not exist; unpack the release first".into());
    }
    let Some(source) = find_wine_dll(&paths.wine, "d3dcompiler_47.dll").or_else(|| {
        let system32 = paths
            .prefix
            .join("drive_c/windows/system32/d3dcompiler_47.dll");
        system32.is_file().then_some(system32)
    }) else {
        return Err(
            "d3dcompiler_47.dll was not found in the Wine runtime; Wine's builtin will be used"
                .into(),
        );
    };
    let target = paths.runtime_dir.join("d3dcompiler_47.dll");
    fs::copy(&source, &target)
        .map_err(|error| format!("cannot copy {}: {error}", source.display()))?;
    Ok("Staged d3dcompiler_47.dll beside the ScarlettPort layer".into())
}

/// The DXVK `dxgi.dll` inside the Proton/Wine build `wine` belongs to:
/// `<proton>/files/lib/wine/dxvk/x86_64-windows/dxgi.dll` (also `lib64`).
fn dxvk_dxgi_source(wine: &str) -> Option<std::path::PathBuf> {
    let wine = Path::new(wine);
    let files = wine.parent()?.parent()?;
    for lib in ["lib", "lib64"] {
        let candidate = files
            .join(lib)
            .join("wine")
            .join("dxvk")
            .join("x86_64-windows")
            .join("dxgi.dll");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Stage DXVK's `dxgi.dll` beside the runtime so `dxgi=n` lets it replace Wine's builtin
/// one. Wine's builtin dxgi builds the D3D12 swapchain through `libvkd3d-1`, which access
/// violates on this title (`0xc0000005`); DXVK's dxgi does not.
fn fix_dxvk_dxgi(paths: &ScarlettPaths) -> Result<String, String> {
    if !paths.runtime_dir.is_dir() {
        return Err(
            "the ScarlettPort runtime folder does not exist; unpack the release first".into(),
        );
    }
    let Some(source) = dxvk_dxgi_source(&paths.wine) else {
        return Err(
            "DXVK's dxgi.dll was not found in the selected runtime; select a Proton build (GE-Proton or Proton Experimental), not system Wine".into(),
        );
    };
    let target = paths.runtime_dir.join("dxgi.dll");
    fs::copy(&source, &target)
        .map_err(|error| format!("cannot copy {}: {error}", source.display()))?;
    Ok("Staged DXVK's dxgi.dll beside the runtime (dxgi=n)".into())
}

/// A 64-bit `dxcompiler.dll` somewhere on the PC, preferring a real DXC over Edge's copy.
fn find_dxc() -> Option<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = util::home_dir() {
        for relative in [
            ".local/share/Steam/steamapps/compatdata",
            ".steam/steam/steamapps/compatdata",
            ".local/share/Steam/steamapps/common",
            ".wine/drive_c",
        ] {
            let path = home.join(relative);
            if path.is_dir() {
                roots.push(path);
            }
        }
    }
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    for root in &roots {
        if let Ok(out) = Command::new("find")
            .arg(root)
            .args(["-maxdepth", "8", "-iname", "dxcompiler.dll", "-print"])
            .output()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let path = std::path::PathBuf::from(line.trim());
                if path.is_file() {
                    candidates.push(path);
                }
            }
        }
    }
    candidates
        .iter()
        .find(|path| !path.to_string_lossy().to_ascii_lowercase().contains("edge"))
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

/// Stage a `dxcompiler.dll` (and `dxil.dll`) beside the runtime. The runtime builds the
/// two-plane composer and a few helpers with DXC; Wine's builtin HLSL compiler refuses
/// them, and without DXC the picture stays black even though frames are drawn.
fn fix_dxc(paths: &ScarlettPaths) -> Result<String, String> {
    if !paths.runtime_dir.is_dir() {
        return Err(
            "the ScarlettPort runtime folder does not exist; unpack the release first".into(),
        );
    }
    if paths.runtime_dir.join("dxcompiler.dll").is_file() {
        return Ok("dxcompiler.dll is already beside the runtime".into());
    }
    let Some(source) = find_dxc() else {
        return Err("no 64-bit dxcompiler.dll was found. Copy one (and dxil.dll) beside ScarlettPort-Runtime.exe, or set SCARLETT_DXC to the folder holding it.".into());
    };
    fs::copy(&source, paths.runtime_dir.join("dxcompiler.dll"))
        .map_err(|error| format!("cannot copy {}: {error}", source.display()))?;
    if let Some(directory) = source.parent() {
        let dxil = directory.join("dxil.dll");
        if dxil.is_file() {
            let _ = fs::copy(&dxil, paths.runtime_dir.join("dxil.dll"));
        }
    }
    Ok(format!("Staged {} beside the runtime", source.display()))
}

fn fix_wine_vkd3d(
    paths: &ScarlettPaths,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    let mut copied = 0usize;
    for windows_arch in ["system32", "syswow64"] {
        let Some(source) = runtime_vkd3d_source(&paths.wine, windows_arch) else {
            continue;
        };
        let target_dir = paths.prefix.join("drive_c/windows").join(windows_arch);
        if !target_dir.is_dir() {
            continue;
        }
        for dll in VKD3D_RUNTIME_DLLS {
            let target = target_dir.join(dll);
            if target.is_file() {
                continue;
            }
            let from = source.join(dll);
            if !from.is_file() {
                continue;
            }
            progress(format!("Staging {dll} into the prefix ({windows_arch})…"));
            fs::copy(&from, &target)
                .map_err(|error| format!("cannot copy {}: {error}", from.display()))?;
            copied += 1;
        }
    }
    if copied == 0 {
        return Ok("The Wine runtime libraries were already present".into());
    }
    Ok(format!(
        "Staged {copied} Wine runtime library file(s) from the selected runtime"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{HostInfo, HostMetrics};

    fn test_paths() -> ScarlettPaths {
        ScarlettPaths {
            fork: Fork::ScarlettPort,
            layer_exe: PathBuf::from("/missing/ScarlettPort-Runtime.exe"),
            runtime_dir: PathBuf::from("/missing"),
            wine: String::new(),
            wine_label: "not found".into(),
            prefix: PathBuf::from("/missing/prefix"),
            game_dir: None,
            game_exe: None,
            streamline_dir: None,
            state_dir: PathBuf::from("/missing/state"),
            logs_dir: PathBuf::from("/missing/logs"),
            controls_file: PathBuf::from("/missing/state/controls.txt"),
        }
    }

    #[test]
    fn required_failures_are_the_launch_blockers() {
        let paths = test_paths();
        let host = HostInfo {
            avx2: true,
            is_64bit: true,
            ..HostInfo::default()
        };
        let metrics = HostMetrics {
            ram_total_mib: 32_000,
            swap_total_mib: 16_000,
            ..HostMetrics::default()
        };
        let checks = run_checks(&paths, &Prefs::default(), &host, &metrics, false);
        let required = required_failures(&checks);
        assert!(required.iter().any(|check| check.id == "wine"));
        assert!(required.iter().any(|check| check.id == "layer"));
        let summary = summary(&checks);
        assert!(summary.total >= 15);
    }

    #[test]
    fn windows_build_parser_accepts_the_registry_shape() {
        let dir = std::env::temp_dir().join(format!("scarlett-build-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        fs::write(
            dir.join("system.reg"),
            "[Software\\\\Microsoft\\\\Windows NT\\\\CurrentVersion]\n\"CurrentBuild\"=\"19045\"\n\n[next]\n",
        )
        .unwrap();
        assert_eq!(wine_windows_build(&dir), Some(19045));
        let _ = fs::remove_dir_all(dir);
    }
}
