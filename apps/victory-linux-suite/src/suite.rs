//! ScarlettPort runtime integration.
//!
//! ScarlettPort's World engine is a plain `ScarlettPort-Runtime.exe` (the `scarlett`
//! crate). The Windows `ScarlettPort.exe` launcher only collects settings and then runs
//! `ScarlettPort-Runtime.exe play <game> …`; `play` itself applies the engine's tuned
//! switch set (`SETTINGS` in the engine's `play.rs`, the "Stable" preset). This module
//! builds the same command line under Wine/Proton, so the TUI drives the layer directly
//! with no `ScarlettPort.exe`:
//!
//! * `play` keeps only a small set of `SCARLETT_*` variables from the environment (the
//!   paths, the log level, the adapter and the input settings — [`KEPT`]); every other
//!   switch reaches it as `--set NAME=VALUE` ([`set_args`]).
//! * The settings the TUI exposes map to `play` options (`--series-s`, `--res`, `--dlss`,
//!   `--fps`, `--framegen`, `--fg-type`) or to `--set` switches.
//! * Shader preparation is the engine's own two steps: `shaders <dump> --jobs N` and
//!   `warm --jobs N`.

use crate::checks::ScarlettPaths;
use crate::config::Prefs;
use crate::util;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// `SCARLETT_*` variables `play` keeps from the environment (the engine's `KEPT` list).
/// Everything else a start must carry goes on the command line as `--set NAME=VALUE`.
pub const KEPT: &[&str] = &[
    "SCARLETT_HOME",
    "SCARLETT_ADAPTER",
    "SCARLETT_CONFIG",
    "SCARLETT_GAME_DIR",
    "SCARLETT_CACHE_DIR",
    "SCARLETT_DATA_DIR",
    "VICTORY_STREAMLINE_DIR",
    "SCARLETT_FIDELITYFX_DIR",
    "SCARLETT_LOG",
    "SCARLETT_ALLOW_MODDED",
    "SCARLETT_MENU_PAD",
    "SCARLETT_NATIVE_MOUSE",
    "SCARLETT_MOUSE_SENS",
    "SCARLETT_MOUSE_INVERT_Y",
    "SCARLETT_WHEEL_SENS",
    "SCARLETT_WHEEL_SCROLL_INVERT",
    "SCARLETT_VEHICLE_AUTO_CENTER",
    "SCARLETT_PROMPTS",
];

/// The DLSS modes `play --dlss` accepts (`DLSS_MODES` in the engine's `play.rs`).
pub const DLSS_MODES: &[&str] = &[
    "off",
    "dlaa",
    "quality",
    "balanced",
    "performance",
    "ultraperformance",
];
/// The Series X picture `play --res` accepts.
pub const RESOLUTIONS: &[&str] = &["1440", "1080to1440", "4k"];
/// The frame-generation kinds `play --fg-type` accepts.
pub const FG_TYPES: &[&str] = &["auto", "dlss", "fsr", "fsr4"];

/// Switches that do not change the translated shaders, so the prepare stamp can ignore
/// them and changing them never forces a re-translation.
const NOT_OF_SHADERS: &[&str] = &[
    "VICTORY_STREAMLINE_DIR",
    "SCARLETT_FIDELITYFX_DIR",
    "SCARLETT_VRAM_BUDGET_MB",
    "SCARLETT_FRAME_INTERVAL_MS",
    "SCARLETT_LOG",
    "SCARLETT_LOG_FILE",
    "SCARLETT_GAME_DIR",
    "SCARLETT_CACHE_DIR",
    "SCARLETT_DATA_DIR",
    "SCARLETT_HOME",
    "SCARLETT_CONFIG",
    "SCARLETT_DISPLAY_MODE",
    "SCARLETT_FULLSCREEN",
    "SCARLETT_PANEL",
    "SCARLETT_LAUNCHER_SETTINGS",
    "SCARLETT_ADAPTER",
    "SCARLETT_SAVE_SLOT",
    "SCARLETT_NATIVE_MOUSE",
    "SCARLETT_MOUSE_SENS",
    "SCARLETT_MOUSE_STICK",
    "SCARLETT_OWN_UPSCALER",
    "SCARLETT_NO_WATCHDOG",
    "SCARLETT_PIPELINE_WAIT_MS",
];

/// The keyboard/mouse map written next to the settings when the user has none. The layer
/// reads it through `bindings.ini` (mouse and keyboard mode), which `play` writes; this
/// file is only a place for the user to keep their own copy.
pub const CONTROLS: &str = "\
menu 1B 00
view 09 00
a 0D 20
b 08 00
x 58 00
y 59 00
up 26 00
down 28 00
left 25 00
right 27 00
lb 51 00
rb 45 00
ls 46 10
rs 48 04
lt 5A 02
rt 43 01
move_up 57 00
move_down 53 00
move_left 41 00
move_right 44 00
look_up 49 00
look_down 4B 00
look_left 4A 00
look_right 4C 00
mouse 1
sensitivity 1
invert_y 0
deadzone 0.2
";

/// Translate a Linux path into a `Z:\…` path Wine understands.
pub fn wine_path(linux_path: &str) -> String {
    let clean = linux_path.replace('/', "\\");
    if clean.starts_with('\\') {
        format!("Z:{clean}")
    } else {
        format!("Z:\\{clean}")
    }
}

fn put(map: &mut Vec<(String, String)>, name: &str, value: impl Into<String>) {
    let value = value.into();
    match map.iter_mut().find(|(key, _)| key == name) {
        Some(entry) => entry.1 = value,
        None => map.push((name.to_string(), value)),
    }
}

/// The `SCARLETT_*` variables and paths of a launch or a prepare pass. Values the engine
/// keeps from the environment ([`KEPT`]) are exported as-is; the rest travel as `--set`.
pub fn settings(prefs: &Prefs, paths: &ScarlettPaths) -> Vec<(String, String)> {
    let mut map: Vec<(String, String)> = Vec::new();

    // Where the game, the shader cache, the saves and the settings live.
    put(
        &mut map,
        "SCARLETT_HOME",
        wine_path(&paths.home_dir().to_string_lossy()),
    );
    put(
        &mut map,
        "SCARLETT_CACHE_DIR",
        wine_path(&paths.cache_dir().to_string_lossy()),
    );
    put(
        &mut map,
        "SCARLETT_DATA_DIR",
        wine_path(&paths.data_dir().to_string_lossy()),
    );
    if let Some(game_dir) = paths.game_dir.as_ref() {
        put(
            &mut map,
            "SCARLETT_GAME_DIR",
            wine_path(&game_dir.to_string_lossy()),
        );
    }
    if let Some(streamline) = paths
        .streamline_dir
        .as_ref()
        .filter(|dir| dir.join("sl.interposer.dll").is_file())
    {
        put(
            &mut map,
            "VICTORY_STREAMLINE_DIR",
            wine_path(&streamline.to_string_lossy()),
        );
    }

    // The engine's own switches the launcher sets beside `play` (play-scarlett.ps1).
    put(&mut map, "SCARLETT_OWN_UPSCALER", "1");
    put(&mut map, "SCARLETT_NO_WATCHDOG", "1");
    put(&mut map, "SCARLETT_PIPELINE_WAIT_MS", "0");

    // The picture settings the launcher owns, so the F1 menu cannot override them.
    put(&mut map, "SCARLETT_LAUNCHER_SETTINGS", "1");
    put(&mut map, "SCARLETT_DLSS_PRESET", prefs.dlss_model.clone());

    if prefs.ray_tracing {
        put(&mut map, "SCARLETT_BVH_BUILDER", "1");
    }
    if prefs.panel {
        put(&mut map, "SCARLETT_PANEL", "1");
    }
    if prefs.window_mode == "borderless" {
        put(&mut map, "SCARLETT_FULLSCREEN", "1");
    }
    if !prefs.mouse_look {
        put(&mut map, "SCARLETT_NATIVE_MOUSE", "0");
        put(&mut map, "SCARLETT_MOUSE_STICK", "0");
    }
    if prefs.allow_modded {
        put(&mut map, "SCARLETT_ALLOW_MODDED", "1");
    }
    if prefs.vram != "auto" {
        if let Ok(gb) = prefs.vram.parse::<u64>() {
            put(&mut map, "SCARLETT_VRAM_BUDGET_MB", (gb * 1024).to_string());
        }
    }
    if !prefs.save_slot.trim().is_empty() {
        put(&mut map, "SCARLETT_SAVE_SLOT", prefs.save_slot.clone());
    }
    if !prefs.adapter.trim().is_empty() {
        put(&mut map, "SCARLETT_ADAPTER", prefs.adapter.clone());
    }
    if prefs.log_level == "warn" {
        put(&mut map, "SCARLETT_LOG", "warn");
    } else {
        put(&mut map, "SCARLETT_LOG", "info");
    }
    // The layer's own log, on a path the TUI can tail from Linux.
    put(
        &mut map,
        "SCARLETT_LOG_FILE",
        wine_path(&paths.layer_log_file().to_string_lossy()),
    );

    for raw in &prefs.extra_settings {
        if let Some((name, value)) = raw.split_once('=') {
            let mut name = name.trim().to_ascii_uppercase();
            if !name.starts_with("SCARLETT_") {
                name = format!("SCARLETT_{name}");
            }
            put(&mut map, &name, value.trim());
        }
    }

    map
}

/// The `--set NAME=VALUE` switches of [`settings`]: everything `play` does not keep from
/// the environment.
pub fn set_args(prefs: &Prefs, paths: &ScarlettPaths) -> Vec<String> {
    settings(prefs, paths)
        .into_iter()
        .filter(|(key, _)| key.starts_with("SCARLETT_") && !KEPT.contains(&key.as_str()))
        .flat_map(|(key, value)| ["--set".to_string(), format!("{key}={value}")])
        .collect()
}

/// The `play` (or `run`) arguments after the executable, driven by `ForkSpec::play_style`.
pub fn play_args(prefs: &Prefs, paths: &ScarlettPaths) -> Result<Vec<String>, String> {
    let spec = paths.fork.spec();
    match spec.play_style.as_str() {
        "darner" => {
            if prefs.allow_modded {
                if let Some(game_exe) = paths.game_exe.as_ref() {
                    return Ok(vec![
                        spec.play_subcommand,
                        wine_path(&game_exe.to_string_lossy()),
                    ]);
                }
            }
            return Ok(Vec::new());
        }
        "larp" => {
            let game_exe = paths
                .game_exe
                .as_ref()
                .ok_or("select your game folder first")?;
            let subcmd = if spec.play_subcommand.is_empty() {
                "run".to_string()
            } else {
                spec.play_subcommand
            };
            return Ok(vec![
                subcmd,
                wine_path(&game_exe.to_string_lossy()),
                "--execute".to_string(),
                "--console".to_string(),
                if prefs.series_s {
                    "series-s".to_string()
                } else {
                    "series-x".to_string()
                },
            ]);
        }
        _ => {}
    }
    let game_exe = paths
        .game_exe
        .as_ref()
        .ok_or("select your game folder first")?;
    let mut args = vec!["play".to_string(), wine_path(&game_exe.to_string_lossy())];
    if prefs.series_s {
        args.push("--series-s".to_string());
    }
    let res = if RESOLUTIONS.contains(&prefs.resolution.as_str()) {
        prefs.resolution.as_str()
    } else {
        "1440"
    };
    args.extend(["--res".to_string(), res.to_string()]);
    let dlss = if DLSS_MODES.contains(&prefs.dlss.as_str()) {
        prefs.dlss.as_str()
    } else {
        "off"
    };
    args.extend(["--dlss".to_string(), dlss.to_string()]);
    args.extend([
        "--fps".to_string(),
        if prefs.fps == 0 { 1000 } else { prefs.fps }.to_string(),
    ]);
    if prefs.framegen {
        args.extend([
            "--framegen".to_string(),
            prefs.fg_times.clamp(2, 6).to_string(),
        ]);
    }
    let fg_type = if FG_TYPES.contains(&prefs.fg_type.as_str()) {
        prefs.fg_type.as_str()
    } else {
        "auto"
    };
    args.extend(["--fg-type".to_string(), fg_type.to_string()]);
    args.extend(set_args(prefs, paths));
    Ok(args)
}

/// The shader-translation step: `shaders <dump> --jobs N`.
pub fn shaders_args(
    _prefs: &Prefs,
    paths: &ScarlettPaths,
    jobs: usize,
) -> Result<Vec<String>, String> {
    let game_dir = game_dir_of(paths)?;
    Ok(vec![
        "shaders".to_string(),
        wine_path(&game_dir.to_string_lossy()),
        "--jobs".to_string(),
        jobs.max(1).to_string(),
    ])
}

/// The pipeline step: `warm --jobs N` (makes the pipelines earlier runs recorded).
pub fn warm_args(jobs: usize) -> Vec<String> {
    vec![
        "warm".to_string(),
        "--jobs".to_string(),
        jobs.max(1).to_string(),
    ]
}

fn game_dir_of(paths: &ScarlettPaths) -> Result<std::path::PathBuf, String> {
    paths
        .game_exe
        .as_ref()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .or_else(|| paths.game_dir.clone())
        .ok_or("select your game folder first".into())
}

/// Point a Wine command at the prefix and export the switch set. Used for a launch and
/// for the prepare steps; `play` itself ignores the non-kept variables and takes them
/// from `--set`, while `shaders`/`warm` read every one of them from the environment.
pub fn apply_env(command: &mut Command, prefs: &Prefs, paths: &ScarlettPaths) {
    command.env("WINEPREFIX", &paths.prefix);
    util::configure_wine_environment(command, &paths.wine);
    if std::env::var_os("WINEDEBUG").is_none() {
        command.env("WINEDEBUG", "-fixme");
    }
    // Expand NVIDIA Linux driver shader cache (default 1 GiB is too small for heavy D3D12/vkd3d-proton
    // titles and causes repeated shader eviction/recompilation).
    if std::env::var_os("__GL_SHADER_DISK_CACHE").is_none() {
        command.env("__GL_SHADER_DISK_CACHE", "1");
    }
    if std::env::var_os("__GL_SHADER_DISK_CACHE_SIZE").is_none() {
        command.env("__GL_SHADER_DISK_CACHE_SIZE", "10737418240");
    }
    if std::env::var_os("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP").is_none() {
        command.env("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "1");
    }
    if std::env::var_os("WINEDLLOVERRIDES").is_none() {
        // vkd3d-proton's own d3d12, Wine's builtin d3dcompiler_47, and — when DXVK's
        // dxgi.dll is staged beside the runtime — DXVK's dxgi in place of Wine's, whose
        // D3D12 swapchain crashes inside libvkd3d-1 on this title.
        let mut overrides = "d3d12,d3d12core=n;d3dcompiler_47=n,b".to_string();
        if paths.runtime_dir.join("dxgi.dll").is_file() {
            overrides.push_str(";dxgi=n");
        }
        command.env("WINEDLLOVERRIDES", overrides);
    }
    if paths.runtime_dir.is_dir() {
        let old_path = std::env::var_os("WINEDLLPATH").unwrap_or_default();
        let mut paths_to_add = vec![paths.runtime_dir.clone()];
        paths_to_add.extend(std::env::split_paths(&old_path));
        if let Ok(value) = std::env::join_paths(paths_to_add) {
            command.env("WINEDLLPATH", value);
        }
    }
    let spec = paths.fork.spec();
    match spec.play_style.as_str() {
        "darner" => {
            command.env(
                "DARNER_NATIVE_MOUSE",
                if prefs.mouse_look { "1" } else { "0" },
            );
            command.env("DARNER_PROMPTS", "auto");
            apply_modded_env(command, &spec, prefs.allow_modded);
        }
        "larp" => {
            for (key, value) in larp_settings(prefs, paths) {
                command.env(key, value);
            }
            apply_modded_env(command, &spec, prefs.allow_modded);
        }
        _ => {
            for (key, value) in settings(prefs, paths) {
                command.env(key, value);
            }
        }
    }
    // Extra environment variables (Vulkan ICD, vkd3d-proton workarounds). `play` clears
    // `SCARLETT_*` but keeps everything else, so non-`SCARLETT_` names survive.
    for raw in &prefs.extra_env {
        if let Some((name, value)) = raw.split_once('=') {
            let name = name.trim();
            if !name.is_empty() {
                command.env(name, value.trim());
            }
        }
    }
}

/// The shader-affecting subset of [`settings`], used for the prepare stamp.
fn shader_settings(prefs: &Prefs, paths: &ScarlettPaths) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = settings(prefs, paths)
        .into_iter()
        .filter(|(key, _)| !NOT_OF_SHADERS.contains(&key.as_str()))
        .collect();
    entries.sort();
    entries
}

fn stamp_content(prefs: &Prefs, paths: &ScarlettPaths) -> String {
    let layer = fs::metadata(&paths.layer_exe)
        .map(|meta| {
            use std::os::unix::fs::MetadataExt;
            format!("{} {}", meta.len(), meta.mtime())
        })
        .unwrap_or_else(|_| "missing".into());
    let game = paths
        .game_dir
        .as_ref()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut lines = vec![layer, game];
    for (key, value) in shader_settings(prefs, paths) {
        lines.push(format!("{key}={value}"));
    }
    lines.join("\n")
}

fn stamp_path(paths: &ScarlettPaths) -> std::path::PathBuf {
    paths.state_dir.join("prepared.txt")
}

/// True when the shaders were already translated for this runtime, game and switch set.
pub fn is_prepared(prefs: &Prefs, paths: &ScarlettPaths) -> bool {
    if paths.fork.spec().prepare_mode == "in_game_f1_preload" {
        return true;
    }
    let Ok(current) = util::sha256_text(&stamp_content(prefs, paths)) else {
        return false;
    };
    fs::read_to_string(stamp_path(paths))
        .map(|stored| stored.trim() == current)
        .unwrap_or(false)
}

/// Run the fork's shader/pipeline prepare step, recording the stamp.
pub fn prepare(
    prefs: &Prefs,
    paths: &ScarlettPaths,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    let spec = paths.fork.spec();
    if spec.prepare_mode == "in_game_f1_preload" {
        return Ok("Darner preloads shaders in-game (F1 → Tools → Preload shaders)".into());
    }
    if paths.wine.trim().is_empty() || !util::executable(Path::new(&paths.wine)) {
        return Err("Wine/Proton is not executable".into());
    }
    fs::create_dir_all(&paths.state_dir).map_err(|error| error.to_string())?;
    if let Some(parent) = paths.layer_log_file().parent() {
        fs::create_dir_all(parent).ok();
    }

    let stamp_file = stamp_path(paths);
    let content = stamp_content(prefs, paths);
    let digest = util::sha256_text(&content)?;
    let already = fs::read_to_string(&stamp_file)
        .map(|stored| stored.trim() == digest)
        .unwrap_or(false);

    if spec.prepare_mode == "env_preload_run" {
        if already {
            return Ok("Pipeline cache already prepared for this runtime and switch set".into());
        }
        progress("Preloading recorded pipelines (LARP_PRELOAD=1)…".into());
        let args = play_args(prefs, paths)?;
        run_step_with_env(
            prefs,
            paths,
            &args,
            &[("LARP_PRELOAD", "1")],
            "pipeline preload",
            progress,
        )?;
        fs::write(&stamp_file, &digest).map_err(|error| error.to_string())?;
        return Ok("Pipelines preloaded".into());
    }

    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(4);

    if already {
        progress("Shader cache already prepared for this runtime and switch set.".into());
    } else {
        progress("Translating shaders (once per runtime build; a few minutes)…".into());
        run_step(
            prefs,
            paths,
            &shaders_args(prefs, paths, jobs)?,
            "shader translation",
            progress,
        )?;
        fs::write(&stamp_file, &digest).map_err(|error| error.to_string())?;
    }

    progress(
        "Making the recorded pipelines (seconds, or minutes after a new build/driver)…".into(),
    );
    run_step(prefs, paths, &warm_args(jobs), "pipeline warm-up", progress)?;
    Ok("Shaders translated and pipelines warmed".into())
}

/// Turn the engine's own progress lines into a short status string. Other lines (the
/// engine's `INFO …` log chatter) are dropped, so the TUI shows real numbers instead of
/// appearing idle while the translation runs.
fn progress_line(line: &str) -> Option<String> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    // "25000 shaders in the cache, file 812 of 2410 (33 %, 41 % of bytes), 173 s"
    if let Some((count, rest)) = t.split_once(" shaders in the cache") {
        if let Some(after) = rest.strip_prefix(", file ") {
            if let Some((_, rest3)) = after.split_once(" of ") {
                if let Some((total, rest4)) = rest3.split_once(" (") {
                    if let Some((bytes, _)) = rest4.split_once(" % of bytes)") {
                        return Some(format!(
                            "Translating shaders: {count}/{total} ({bytes}% of bytes)"
                        ));
                    }
                }
            }
        }
        return Some(format!("Shaders in the cache: {count}"));
    }
    if let Some((count, _)) = t.split_once(" in the library,") {
        return Some(format!("Pipelines in the library: {count}"));
    }
    if let Some((records, _)) = t.split_once(" records:") {
        return Some(format!("Pipelines: {records} records"));
    }
    if t.contains(" do not translate") || (t.contains(" translated,") && t.contains("refused")) {
        return Some(t.to_string());
    }
    None
}

fn apply_modded_env(command: &mut Command, spec: &crate::config::ForkSpec, allow_modded: bool) {
    if spec.allow_modded_env.is_empty() || !spec.supports_viper_mods {
        return;
    }
    if spec.allow_modded_opt_out {
        command.env(&spec.allow_modded_env, if allow_modded { "0" } else { "1" });
    } else if allow_modded {
        command.env(&spec.allow_modded_env, "1");
    }
}

fn larp_settings(prefs: &Prefs, paths: &ScarlettPaths) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(dir) = &paths.game_dir {
        env.push(("LARP_GAME_DIR".into(), wine_path(&dir.to_string_lossy())));
    }
    env.push((
        "LARP_CACHE_DIR".into(),
        wine_path(&paths.cache_dir().to_string_lossy()),
    ));
    env.push((
        "LARP_DATA_DIR".into(),
        wine_path(&paths.data_dir().to_string_lossy()),
    ));
    let res = match prefs.resolution.as_str() {
        "2160" | "1440" | "1080" | "936" | "720" => format!("{}p", prefs.resolution),
        other => other.to_string(),
    };
    env.push(("LARP_RESOLUTION".into(), res));
    env.push((
        "LARP_DISPLAY_MODE".into(),
        if prefs.window_mode == "windowed" {
            "windowed".into()
        } else {
            "borderless".into()
        },
    ));
    if prefs.fps > 0 {
        env.push(("LARP_FRAME_RATE".into(), prefs.fps.to_string()));
    }
    let upscaler = match prefs.dlss.as_str() {
        "off" => "off",
        "fsr" => "fsr",
        "dittosr" => "dittosr",
        _ => "dlss",
    };
    env.push(("LARP_UPSCALER".into(), upscaler.into()));
    env.push((
        "LARP_FRAME_GENERATION".into(),
        if prefs.framegen {
            format!("{}x", prefs.fg_times.clamp(2, 6))
        } else {
            "off".into()
        },
    ));
    if prefs.fg_type != "auto" {
        env.push(("LARP_FRAME_GENERATOR".into(), prefs.fg_type.clone()));
    }
    if let Some(dir) = &paths.streamline_dir {
        env.push((
            "LARP_STREAMLINE_DIR".into(),
            wine_path(&dir.to_string_lossy()),
        ));
    }
    env.push((
        "LARP_MOUSE_CAMERA".into(),
        if prefs.mouse_look {
            "direct".into()
        } else {
            "stick".into()
        },
    ));
    env.push(("LARP_PROMPTS".into(), "auto".into()));
    env.push((
        "LARP_PERF_OVERLAY".into(),
        if prefs.panel { "1".into() } else { "0".into() },
    ));
    env.push((
        "LARP_LOG".into(),
        if prefs.log_level == "quiet" {
            "warn".into()
        } else {
            "info".into()
        },
    ));
    // Wine/vkd3d-proton defaults: bound parallel pipeline workers to avoid OOM/ptxas spikes
    // and skip cached PSO blobs (which can corrupt/crash under Wine/vkd3d-proton).
    env.push(("LARP_PRELOAD_THREADS".into(), "low".into()));
    env.push(("LARP_PIPELINE_BLOBS".into(), "0".into()));
    env
}

fn run_step(
    prefs: &Prefs,
    paths: &ScarlettPaths,
    args: &[String],
    what: &str,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    run_step_with_env(prefs, paths, args, &[], what, progress)
}

fn run_step_with_env(
    prefs: &Prefs,
    paths: &ScarlettPaths,
    args: &[String],
    extra_env: &[(&str, &str)],
    what: &str,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    let mut command = Command::new(&paths.wine);
    apply_env(&mut command, prefs, paths);
    for (k, v) in extra_env {
        command.env(k, v);
    }
    command
        .current_dir(&paths.runtime_dir)
        .arg(&paths.layer_exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {what}: {error}"))?;
    // Progress goes to stdout; drain stderr in a thread so a full pipe cannot block us.
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut sink = Vec::new();
            let mut reader = std::io::BufReader::new(stderr);
            let _ = reader.read_to_end(&mut sink);
        });
    }
    if let Some(stdout) = child.stdout.take() {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if let Some(message) = progress_line(&line) {
                progress(message);
            }
        }
    }
    let status = child
        .wait()
        .map_err(|error| format!("{what} failed: {error}"))?;
    if !status.success() {
        return Err(format!("{what} exited with {status}"));
    }
    Ok(())
}

/// Write the default controls file if the user has not created one.
pub fn ensure_controls(paths: &ScarlettPaths) -> Result<(), String> {
    if paths.fork.spec().play_style != "scarlett_port" || paths.controls_file.is_file() {
        return Ok(());
    }
    if let Some(parent) = paths.controls_file.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&paths.controls_file, CONTROLS).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fork;

    fn test_paths() -> ScarlettPaths {
        ScarlettPaths {
            fork: Fork::ScarlettPort,
            layer_exe: "/missing/ScarlettPort-Runtime.exe".into(),
            runtime_dir: "/missing".into(),
            wine: String::new(),
            wine_label: "not found".into(),
            prefix: "/missing/prefix".into(),
            game_dir: None,
            game_exe: None,
            streamline_dir: None,
            state_dir: "/missing/state".into(),
            logs_dir: "/missing/logs".into(),
            controls_file: "/missing/state/controls.txt".into(),
        }
    }

    #[test]
    fn wine_paths_are_prefixed_with_z_drive() {
        assert_eq!(wine_path("/home/example/games"), "Z:\\home\\example\\games");
    }

    #[test]
    fn kept_matches_the_engine_list() {
        // The engine's KEPT list (play.rs) must stay in step with ours.
        assert!(KEPT.contains(&"SCARLETT_GAME_DIR"));
        assert!(KEPT.contains(&"VICTORY_STREAMLINE_DIR"));
        assert!(!KEPT.contains(&"SCARLETT_BVH_BUILDER"));
    }

    #[test]
    fn play_args_follow_the_options() {
        let mut prefs = Prefs::default();
        let mut paths = test_paths();
        paths.game_exe = Some("/games/title/game.exe".into());
        paths.game_dir = Some("/games/title".into());
        let args = play_args(&prefs, &paths).unwrap();
        assert_eq!(args[0], "play");
        assert!(args[1].ends_with("game.exe"));
        assert!(args.contains(&"--series-s".to_string()));
        assert!(args.contains(&"--dlss".to_string()));
        // A switch the engine does not keep is a --set.
        assert!(args.iter().any(|a| a.starts_with("SCARLETT_")));
        // Paths the engine keeps are not on the command line.
        assert!(!args.iter().any(|a| a.starts_with("SCARLETT_GAME_DIR=")));
        prefs.resolution = "1440".into();
        let args = play_args(&prefs, &paths).unwrap();
        let res = args.iter().position(|a| a == "--res").unwrap();
        assert_eq!(args[res + 1], "1440");
    }

    #[test]
    fn darner_skips_play_args_and_prepare() {
        let prefs = Prefs {
            fork: Fork::Darner,
            allow_modded: false,
            ..Prefs::default()
        };
        let mut paths = test_paths();
        paths.fork = Fork::Darner;
        assert!(play_args(&prefs, &paths).unwrap().is_empty());
        assert!(is_prepared(&prefs, &paths));

        let modded_prefs = Prefs {
            fork: Fork::Darner,
            allow_modded: true,
            ..Prefs::default()
        };
        paths.game_exe = Some(std::path::PathBuf::from(
            "/games/GTA6/game_scarlett_master.viper",
        ));
        let modded_args = play_args(&modded_prefs, &paths).unwrap();
        assert_eq!(modded_args[0], "play");
        assert!(modded_args[1].ends_with("game_scarlett_master.viper"));
        assert_eq!(Fork::Darner.spec().allow_modded_env, "DARNER_ALLOW_MODDED");
    }

    #[test]
    fn larp_uses_run_execute_and_opt_out_mods() {
        let prefs = Prefs {
            fork: Fork::Larp,
            series_s: true,
            allow_modded: false,
            ..Prefs::default()
        };
        let mut paths = test_paths();
        paths.fork = Fork::Larp;
        paths.game_exe = Some(std::path::PathBuf::from(
            "/games/GTA6/game_scarlett_master.exe",
        ));
        let args = play_args(&prefs, &paths).unwrap();
        assert_eq!(args[0], "run");
        assert!(args[1].ends_with("game_scarlett_master.exe"));
        assert_eq!(args[2], "--execute");
        assert_eq!(args[3], "--console");
        assert_eq!(args[4], "series-s");
        assert!(!is_prepared(&prefs, &paths));
        assert_eq!(Fork::Larp.spec().allow_modded_env, "LARP_NO_MODS");
        assert!(Fork::Larp.spec().allow_modded_opt_out);
    }
}
