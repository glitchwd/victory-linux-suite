use crate::checks::{Check, Status};
use crate::host::{HostInfo, HostMetrics};
use crate::metrics::{LogLine, RunStats};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Tip,
    Warn,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tip => "TIP",
            Self::Warn => "WARN",
            Self::Error => "ERR",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: Severity,
    pub title: String,
    pub hint: String,
    pub check_id: Option<&'static str>,
}

impl Finding {
    fn new(severity: Severity, title: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            severity,
            title: title.into(),
            hint: hint.into(),
            check_id: None,
        }
    }

    fn for_check(check: &Check) -> Self {
        let severity = if check.status == Status::Fail {
            if check.required {
                Severity::Error
            } else {
                Severity::Warn
            }
        } else {
            Severity::Warn
        };
        Self {
            severity,
            title: format!("{}: {}", check.title, check.detail),
            hint: check.hint.clone(),
            check_id: Some(check.id),
        }
    }
}

pub fn build_findings(
    checks: &[Check],
    host: &HostInfo,
    metrics: &HostMetrics,
    logs: &[LogLine],
    stats: &RunStats,
    running: bool,
    gamescope: bool,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut seen = Vec::new();
    let mut push = |finding: Finding| {
        if seen.iter().any(|title| title == &finding.title) {
            return;
        }
        seen.push(finding.title.clone());
        findings.push(finding);
    };

    for check in checks.iter().filter(|check| check.status.needs_attention()) {
        push(Finding::for_check(check));
    }

    if !host.avx2 {
        push(Finding::new(
            Severity::Error,
            "CPU without AVX2",
            "ScarlettPort's layer uses AVX2. It cannot run on this CPU under Wine.",
        ));
    }
    if metrics.ram_total_mib > 0 && metrics.ram_total_mib < 15_000 {
        push(Finding::new(
            Severity::Warn,
            "Less than 16 GB of RAM",
            "The launcher recommends 16 GB minimum and 32 GB for comfort. Close other apps and add swap.",
        ));
    }
    if metrics.swap_total_mib < 8192 && metrics.ram_total_mib < 31_000 {
        push(Finding::new(
            Severity::Tip,
            "Small swap on a 16 GB host",
            "The launcher recommends a 24 GB page file on 16 GB. Add 8–24 GB of swap for the shader cache and streaming.",
        ));
    }
    if host.gpu_vendor() == "AMD" || host.gpu_vendor() == "Intel" {
        push(Finding::new(
            Severity::Tip,
            "AMD / Intel GPU profile",
            "ScarlettPort's tested path is NVIDIA RTX with DLSS. Use the Series S profile; AMD and Intel are untested upstream.",
        ));
    }
    if host.gpu_vendor() == "NVIDIA" && !host.is_nvidia_rtx() {
        push(Finding::new(
            Severity::Tip,
            "NVIDIA GPU without RTX features",
            "DLSS frame generation needs RTX 40/50. ScarlettPort runs with FSR or without upscaling.",
        ));
    }
    let software_vulkan = |name: &str| {
        name.starts_with("lvp")
            || name.contains("swrast")
            || name.starts_with("dzn")
            || name.starts_with("virtio")
    };
    if !host.vulkan_icds.is_empty() && !host.vulkan_icds.iter().any(|name| !software_vulkan(name)) {
        push(Finding::new(
            Severity::Warn,
            "Only software Vulkan is available",
            "Install the vendor Vulkan driver (nvidia-utils, vulkan-radeon or mesa-vulkan-drivers). llvmpipe is not playable.",
        ));
    }
    if gamescope && crate::util::find_in_path(&["gamescope"]).is_none() {
        push(Finding::new(
            Severity::Warn,
            "Gamescope enabled but missing",
            "Disable Gamescope with [G], or install gamescope with your package manager.",
        ));
    }
    if !running && stats.errors > 0 {
        push(Finding::new(
            Severity::Warn,
            "Previous session logged errors",
            "Open the Monitor log and the Troubleshoot tab for the matching fix.",
        ));
    }

    for line in logs.iter().rev().take(400) {
        let text = line.text.to_ascii_lowercase();
        if text.contains("wine binary was not upgraded correctly")
            || text.contains("wrong wineserver")
        {
            push(Finding::new(
                Severity::Error,
                "Wine server / runtime mismatch",
                "A wineserver from another Wine build is holding this prefix. Stop old launchers, then run Environment → Wine server (or `wineserver -k` with the same WINEPREFIX).",
            ));
        } else if text.contains("c0000135") || text.contains("status_dll_not_found") {
            push(Finding::new(
                Severity::Error,
                "A DLL is missing in the prefix",
                "Stage the Wine vkd3d libraries and VKD3D-Proton from the Environment tab: a prefix made by another Wine build lacks libvkd3d-*.dll.",
            ));
        } else if text.contains("d3dcompiler_47") || text.contains("d3dcompiler47") {
            push(Finding::new(
                Severity::Warn,
                "D3DCompiler 47 missing",
                "Stage d3dcompiler_47.dll beside ScarlettPort-Runtime.exe from the selected Wine runtime, or let Wine's builtin load it.",
            ));
        } else if vkd3d_load_failure(&text)
            || (text.contains("d3d12.dll")
                && contains_any(
                    &text,
                    &[
                        "fail",
                        "missing",
                        "not found",
                        "could not load",
                        "failed to load",
                        "cannot load",
                        "unable to load",
                    ],
                ))
        {
            push(Finding::new(
                Severity::Error,
                "VKD3D-Proton not loaded",
                "Install VKD3D-Proton beside the ScarlettPort layer. Verify that WINEDLLPATH points at that folder.",
            ));
        } else if text.contains("vkcreategraphicspipelines") && text.contains("0xc0000005") {
            push(Finding::new(
                Severity::Error,
                "Vulkan pipeline crash (0xc0000005)",
                "NVIDIA/VKD3D-Proton crashed during vkCreateGraphicsPipelines. Try setting VKD3D_CONFIG=no_gpl in Extra Env, or update the GPU driver / VKD3D-Proton.",
            ));
        } else if text.contains("vk_error_device_lost") {
            push(Finding::new(
                Severity::Warn,
                "Vulkan device loss",
                "Update the GPU driver, verify the Vulkan ICD, then clear the shader cache before relaunching.",
            ));
        } else if text.contains("shader model 6.6")
            || text.contains("createpipelinestate")
            || (text.contains("pipeline") && text.contains("fail"))
        {
            push(Finding::new(
                Severity::Error,
                "Pipeline creation rejected",
                "This usually means the VKD3D-Proton build is old or the GPU driver is too old for the translated shaders.",
            ));
        } else if text.contains("no nvidia files")
            || ((text.contains("streamline") || text.contains("sl.interposer"))
                && contains_any(
                    &text,
                    &[
                        "not found",
                        "missing",
                        "fail",
                        "unable",
                        "could not",
                        "unavailable",
                    ],
                ))
        {
            push(Finding::new(
                Severity::Tip,
                "DLSS / Streamline not found",
                "Point --streamline-dir at the unpacked NVIDIA Streamline SDK, or drop a `streamline` folder beside ScarlettPort-Runtime.exe.",
            ));
        } else if text.contains("unhandled exception")
            || text.contains("backtracebreakpad")
            || text.contains("minidumpwritedump")
            || (text.contains("panicked at") && text.contains("thread"))
        {
            push(Finding::new(
                Severity::Error,
                "ScarlettPort layer crashed",
                "Check RAM/VRAM pressure, use the Series S profile, and verify the VKD3D-Proton files beside the layer.",
            ));
        } else if device_memory_error(&text) {
            push(Finding::new(
                Severity::Warn,
                "GPU out of memory",
                "The card (or the driver's pinned memory) ran out, not the host RAM: a swapfile cannot back device memory. Close other apps, use the Series S profile, lower the resolution and texture streaming, and turn Frame Generation off.",
            ));
        } else if host_memory_error(&text) {
            push(Finding::new(
                Severity::Warn,
                "Out of memory",
                "Close other apps, add swap, use the Series S profile, and lower texture streaming.",
            ));
        } else if text.contains("game_scarlett_master.exe") {
            push(Finding::new(
                Severity::Error,
                "Game build not found",
                "Point the console at your game folder.",
            ));
        } else if text.contains("failed to create dri2 screen") {
            push(Finding::new(
                Severity::Tip,
                "EGL/DRI2 fallback",
                "Check that the GPU Vulkan ICD is installed and that the prefix uses the same GPU as the X/Wayland session.",
            ));
        }
    }

    findings.truncate(24);
    findings
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// A real vkd3d-proton load failure. The bare string `vkd3d` is not one: vkd3d-proton
/// itself, the Vulkan loader and the NVIDIA driver log allocation, extension and feature
/// errors on lines that also carry the `vkd3d` prefix, and the suite cannot silence them
/// (`WINEDEBUG=-fixme` only affects Wine, not the DLLs). Require loader wording instead.
fn vkd3d_load_failure(text: &str) -> bool {
    text.contains("vkd3d")
        && contains_any(
            text,
            &[
                "import_dll",
                "c0000135",
                "status_dll_not_found",
                "failed to load",
                "could not load",
                "cannot load",
                "no such file",
                "dll not found",
                "unimplemented function",
            ],
        )
}

/// Device memory — VRAM and the driver's pinned pages — is exhausted. vkd3d-proton, the
/// Vulkan loader and the NVIDIA driver all report it, and no amount of swap can back it.
fn device_memory_error(text: &str) -> bool {
    contains_any(
        text,
        &[
            "vk_error_out_of_device_memory",
            "out_of_device_memory",
            "nv_err_no_memory",
            "nv01_memory",
        ],
    ) || (contains_any(text, &["vkd3d", "vulkan", "nvrm"])
        && contains_any(text, &["out of memory", "no_memory", "failed to allocate"]))
}

/// Host RAM exhaustion: the allocator, not the GPU, gave up.
fn host_memory_error(text: &str) -> bool {
    contains_any(
        text,
        &["out of memory", "bad_alloc", "cannot allocate memory"],
    )
}

pub fn classify_error_line(line: &str) -> Option<Finding> {
    let text = line.to_ascii_lowercase();
    if text.contains("c0000135") || text.contains("status_dll_not_found") {
        Some(Finding::new(
            Severity::Error,
            "A DLL is missing in the prefix",
            "Stage the Wine vkd3d libraries and VKD3D-Proton from the Environment tab.",
        ))
    } else if text.contains("d3dcompiler_47") {
        Some(Finding::new(
            Severity::Warn,
            "D3DCompiler 47 missing",
            "Stage d3dcompiler_47.dll beside ScarlettPort-Runtime.exe, or let Wine's builtin load it.",
        ))
    } else if text.contains("vk_error_device_lost") {
        Some(Finding::new(
            Severity::Error,
            "GPU device lost",
            "Update the driver, check the Vulkan ICD, then clear the shader cache.",
        ))
    } else if device_memory_error(&text) {
        Some(Finding::new(
            Severity::Error,
            "GPU out of memory",
            "The card (or the driver's pinned memory) ran out, not the host RAM: NV_ERR_NO_MEMORY / VK_ERROR_OUT_OF_DEVICE_MEMORY, which no swapfile can back. Close other apps, use the Series S profile, lower the resolution and texture streaming, and turn Frame Generation off.",
        ))
    } else if host_memory_error(&text) || text.contains("no_memory") {
        Some(Finding::new(
            Severity::Error,
            "Out of memory",
            "The host ran out of memory. Give the prefix a large disk swapfile (RAM + page file ≥ 52 GiB): see [2] Environment → RAM + page file.",
        ))
    } else if text.contains("unhandled exception") || text.contains("backtracebreakpad") {
        Some(Finding::new(
            Severity::Error,
            "Layer exception",
            "The title crashed. Most often the host ran out of memory (a swapfile of RAM + page file ≥ 52 GiB, see [2]) or a shader was refused; check both before relaunching.",
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::{Group, Status};
    use crate::metrics::{RunStats, Severity as LogSeverity};

    fn check(id: &'static str, status: Status, required: bool) -> Check {
        Check {
            id,
            group: Group::Runtime,
            title: "Test check",
            required,
            status,
            detail: "detail".into(),
            hint: "hint".into(),
            fix: None,
        }
    }

    #[test]
    fn failed_required_checks_are_errors() {
        let checks = vec![check("vkd3d", Status::Fail, true)];
        let findings = build_findings(
            &checks,
            &HostInfo::default(),
            &HostMetrics::default(),
            &[],
            &RunStats::default(),
            false,
            false,
        );
        assert!(findings
            .iter()
            .any(|finding| finding.severity == Severity::Error));
    }

    #[test]
    fn log_rules_find_dll_and_pipeline_errors() {
        let line = LogLine {
            text: "import_dll failed: libvkd3d-1.dll not found (c0000135)".into(),
            severity: LogSeverity::Error,
            is_metric: false,
            path_hidden: false,
            preview: None,
        };
        let findings = build_findings(
            &[],
            &HostInfo::default(),
            &HostMetrics::default(),
            &[line],
            &RunStats::default(),
            true,
            false,
        );
        assert!(findings.iter().any(|finding| finding.title.contains("DLL")));
    }

    fn findings_for(line: &str) -> Vec<Finding> {
        let line = LogLine {
            text: line.into(),
            severity: LogSeverity::Error,
            is_metric: false,
            path_hidden: false,
            preview: None,
        };
        build_findings(
            &[],
            &HostInfo::default(),
            &HostMetrics::default(),
            &[line],
            &RunStats::default(),
            true,
            false,
        )
    }

    #[test]
    fn a_vkd3d_allocation_error_is_not_a_missing_dll() {
        // vkd3d-proton logs its own allocation failures; they are not a loader problem.
        let findings = findings_for(
            "err:vkd3d-proton:vkd3d_allocate_device_memory: Failed to allocate device memory",
        );
        assert!(!findings
            .iter()
            .any(|finding| finding.title.contains("VKD3D-Proton not loaded")));
        assert!(findings
            .iter()
            .any(|finding| finding.title.contains("GPU out of memory")));
    }

    #[test]
    fn a_missing_libvkd3d_is_still_a_load_failure() {
        let findings = findings_for("err:module:import_dll Library libvkd3d-1.dll not found");
        assert!(findings
            .iter()
            .any(|finding| finding.title.contains("VKD3D-Proton not loaded")));
    }

    #[test]
    fn the_nvidia_driver_oom_points_at_vram_not_at_swap() {
        let finding = classify_error_line(
            "NVRM: GPU0 nvCheckOkFailedNoLog: Check failed: Out of memory [NV_ERR_NO_MEMORY] \
             (0x00000051) returned from _memdescAllocInternal(pMemDesc) @ mem_desc.c:1348",
        )
        .expect("the driver line is classified");
        assert_eq!(finding.title, "GPU out of memory");
        assert!(!finding.hint.contains("52 GiB"));
    }

    #[test]
    fn a_host_allocator_failure_still_points_at_the_swapfile() {
        let finding =
            classify_error_line("terminate called after throwing an instance of 'std::bad_alloc'")
                .expect("bad_alloc is classified");
        assert_eq!(finding.title, "Out of memory");
        assert!(finding.hint.contains("swapfile"));
    }

    #[test]
    fn darner_loaded_mods_line_is_not_vkd3d_failure() {
        let findings = findings_for(
            "# beside darner.exe (mods, loaded instead of Windows' own): dxgi.dll d3d12.dll",
        );
        assert!(!findings
            .iter()
            .any(|f| f.title.contains("VKD3D-Proton not loaded")));
    }

    #[test]
    fn normal_winevulkan_and_streamline_lines_do_not_false_positive() {
        let f1 = findings_for("trace:vulkan:winevulkan_init Vulkan loader initialized");
        assert!(!f1.iter().any(|f| f.title.contains("Vulkan device loss")));

        let f2 = findings_for("INFO streamline: sl.interposer.dll loaded");
        assert!(!f2.iter().any(|f| f.title.contains("Streamline not found")));
    }

    #[test]
    fn vk_create_graphics_pipelines_crash_is_reported() {
        let findings = findings_for(
            "450:err:vulkan:vkCreateGraphicsPipelines Exception 0xc0000005 in Unix call.",
        );
        assert!(findings
            .iter()
            .any(|f| f.title.contains("Vulkan pipeline crash")));
    }
}
