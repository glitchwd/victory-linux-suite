use crate::private_files;
use crate::runner::DisplayOptions;
use crate::theme::{AnimMode, ThemePalette};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Declarative fork descriptor loaded from `forks/<id>.json` so every fork introduces
/// its own executable names, mod flag env var, and launch behavior to the suite.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct ForkSpec {
    pub id: String,
    pub label: String,
    pub summary: String,
    pub exe_names: Vec<String>,
    pub allow_modded_env: String,
    #[serde(default)]
    pub allow_modded_opt_out: bool,
    pub play_subcommand: String,
    #[serde(default)]
    pub play_style: String,
    #[serde(default)]
    pub env_prefix: String,
    pub supports_viper_mods: bool,
    pub prepare_mode: String,
    #[serde(default)]
    pub logs_location: String,
    pub log_pattern: String,
    #[serde(default)]
    pub runtime_dir_from_exe: bool,
    #[serde(default)]
    pub search_paths: Vec<String>,
    pub tested: bool,
    pub install_hint: String,
    #[serde(default)]
    pub fix_hint: String,
}

const SCARLETT_PORT_SPEC_JSON: &str = include_str!("../forks/scarlett_port.json");
const DARNER_SPEC_JSON: &str = include_str!("../forks/darner.json");
const LARP_SPEC_JSON: &str = include_str!("../forks/larp.json");

fn load_runtime_forks(specs: &mut Vec<ForkSpec>, dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    for path in paths {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(spec) = serde_json::from_str::<ForkSpec>(&raw) else {
            continue;
        };
        if spec.id.trim().is_empty() {
            continue;
        }
        if let Some(existing) = specs.iter_mut().find(|s| s.id == spec.id) {
            *existing = spec;
        } else {
            specs.push(spec);
        }
    }
}

fn fork_registry() -> &'static Vec<ForkSpec> {
    static REGISTRY: OnceLock<Vec<ForkSpec>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut specs = vec![
            serde_json::from_str::<ForkSpec>(SCARLETT_PORT_SPEC_JSON)
                .expect("valid built-in scarlett_port.json"),
            serde_json::from_str::<ForkSpec>(DARNER_SPEC_JSON).expect("valid built-in darner.json"),
            serde_json::from_str::<ForkSpec>(LARP_SPEC_JSON).expect("valid built-in larp.json"),
        ];
        if let Some(exe_dir) = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
        {
            load_runtime_forks(&mut specs, &exe_dir.join("forks"));
        }
        if let Some(cfg) = config_root() {
            load_runtime_forks(&mut specs, &cfg.join("forks"));
        }
        specs
    })
}

/// Which compatibility-layer fork is active (index into [`fork_registry`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fork(usize);

impl Serialize for Fork {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Fork {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Ok(Self::from_id(&id).unwrap_or(Self::ScarlettPort))
    }
}

impl Fork {
    #[allow(non_upper_case_globals)]
    pub const ScarlettPort: Fork = Fork(0);
    #[allow(non_upper_case_globals)]
    pub const Darner: Fork = Fork(1);
    #[allow(non_upper_case_globals)]
    pub const Larp: Fork = Fork(2);

    pub fn all() -> Vec<Fork> {
        (0..fork_registry().len()).map(Fork).collect()
    }

    pub fn from_id(id: &str) -> Option<Self> {
        fork_registry()
            .iter()
            .position(|s| s.id.eq_ignore_ascii_case(id.trim()))
            .map(Fork)
    }

    pub fn spec(self) -> ForkSpec {
        fork_registry()
            .get(self.0)
            .cloned()
            .unwrap_or_else(|| fork_registry()[0].clone())
    }

    pub fn id(self) -> &'static str {
        fork_registry()
            .get(self.0)
            .map(|s| s.id.as_str())
            .unwrap_or("scarlett_port")
    }

    pub fn label(self) -> &'static str {
        fork_registry()
            .get(self.0)
            .map(|s| s.label.as_str())
            .unwrap_or("ScarlettPort")
    }

    pub fn exe_name(self) -> &'static str {
        fork_registry()
            .get(self.0)
            .and_then(|s| s.exe_names.first())
            .map(String::as_str)
            .unwrap_or("ScarlettPort-Runtime.exe")
    }

    pub fn from_exe_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        Self::all().into_iter().find(|fork| {
            fork.spec()
                .exe_names
                .iter()
                .any(|candidate| name.eq_ignore_ascii_case(candidate))
        })
    }
}

/// A saved ScarlettPort setup, recalled from the loadout panel.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub fork: Fork,
    pub layer_exe: String,
    pub runtime_dir: String,
    pub game_dir: String,
    pub wine: String,
    pub prefix: String,
    pub streamline_dir: String,
}

impl Profile {
    pub fn from_prefs(name: &str, prefs: &Prefs) -> Self {
        let mut layer_exe = prefs.active_exe_pref().to_owned();
        let mut runtime_dir = prefs.runtime_dir.clone();
        // Fill the runtime from the folder when it is not set explicitly.
        if layer_exe.trim().is_empty() && !runtime_dir.trim().is_empty() {
            let dir = crate::util::expand_path(&runtime_dir);
            let spec = prefs.fork.spec();
            for candidate_name in &spec.exe_names {
                let candidate = dir.join(candidate_name);
                if candidate.is_file() {
                    layer_exe = candidate.to_string_lossy().into_owned();
                    runtime_dir = dir.to_string_lossy().into_owned();
                    break;
                }
            }
        }
        Self {
            name: name.to_owned(),
            fork: prefs.fork,
            layer_exe,
            runtime_dir,
            game_dir: prefs.game_dir.clone(),
            wine: prefs.wine.clone(),
            prefix: prefs.prefix.clone(),
            streamline_dir: prefs.streamline_dir.clone(),
        }
    }

    pub fn apply(&self, prefs: &mut Prefs) {
        prefs.set_fork_exe(self.fork, self.layer_exe.clone());
        prefs.runtime_dir = self.runtime_dir.clone();
        prefs.game_dir = self.game_dir.clone();
        prefs.wine = self.wine.clone();
        prefs.prefix = self.prefix.clone();
        prefs.streamline_dir = self.streamline_dir.clone();
    }
}

pub fn sanitize_profile_name(raw: &str) -> Option<String> {
    let name: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(40)
        .collect();
    if name.is_empty()
        || !name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        None
    } else {
        Some(name)
    }
}

pub fn profiles_dir() -> Option<PathBuf> {
    config_root().map(|root| root.join("profiles"))
}

pub fn list_profiles() -> Vec<Profile> {
    let Some(dir) = profiles_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut profiles: Vec<Profile> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter_map(|path| fs::read_to_string(&path).ok())
        .filter_map(|raw| serde_json::from_str::<Profile>(&raw).ok())
        .collect();
    profiles.sort_by_key(|profile| profile.name.to_lowercase());
    profiles
}

pub fn save_profile(profile: &Profile) -> Result<(), String> {
    let Some(dir) = profiles_dir() else {
        return Err("cannot resolve the config directory".into());
    };
    private_files::directory(&dir).map_err(|e| e.to_string())?;
    let name = sanitize_profile_name(&profile.name).ok_or("invalid profile name")?;
    let path = dir.join(format!("{name}.json"));
    let json = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    private_files::write_config(&path, json.as_bytes()).map_err(|e| e.to_string())
}

pub fn delete_profile(name: &str) -> Result<(), String> {
    let Some(dir) = profiles_dir() else {
        return Err("cannot resolve the config directory".into());
    };
    let name = sanitize_profile_name(name).ok_or("invalid profile name")?;
    let path = dir.join(format!("{name}.json"));
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Active compatibility-layer fork (`ScarlettPort`, `Darner`, or `LARP`).
    pub fork: Fork,
    /// Folder holding the ScarlettPort runtime (`ScarlettPort-Runtime.exe`) and its
    /// `D3D12` folder.
    pub runtime_dir: String,
    /// The runtime itself. `ScarlettPort-Runtime.exe` is what runs; `ScarlettPort.exe`
    /// (the Windows launcher) is accepted as a pointer to its sibling under `runtime\`.
    pub layer_exe: String,
    /// Saved path to `darner.exe` for the Darner fork.
    pub darner_exe: String,
    /// Saved path to `larp.exe` for the LARP fork.
    pub larp_exe: String,
    /// Saved executable paths for custom runtime-loaded forks (keyed by fork `id`).
    pub fork_exes: BTreeMap<String, String>,
    /// The title's folder, or its main `.exe`.
    pub game_dir: String,
    /// NVIDIA Streamline SDK folder (holds `sl.interposer.dll`). Empty = DLSS off.
    pub streamline_dir: String,
    pub wine: String,
    pub prefix: String,
    pub gamescope: bool,
    pub auto_prepare: bool,
    pub show_error_popups: bool,
    pub display: DisplayOptions,
    /// The console profile the title sees. Series S is the recommended default.
    pub series_s: bool,
    /// Series X picture: `1440`, `1080to1440` or `4k` (`play --res`).
    pub resolution: String,
    /// `play --dlss`: off, dlaa, quality, balanced, performance, ultraperformance.
    pub dlss: String,
    /// The DLSS model (`SCARLETT_DLSS_PRESET`): "" is the default, else auto, k, j, m, l.
    pub dlss_model: String,
    /// Frame generation on (`play --framegen`).
    pub framegen: bool,
    /// Frames shown for each one rendered while frame generation is on: 2 to 6.
    pub fg_times: u32,
    /// Which frame generation (`play --fg-type`): auto, dlss, fsr or fsr4.
    pub fg_type: String,
    /// Frame rate cap (`play --fps`; 0 = the runtime's own pacing).
    pub fps: u32,
    /// VRAM budget in GB (`SCARLETT_VRAM_BUDGET_MB`), or `auto`.
    pub vram: String,
    /// The title's own ray-traced indirect light (`SCARLETT_BVH_BUILDER`).
    pub ray_tracing: bool,
    /// The fps/stat overlay (`SCARLETT_PANEL`; F3 in game).
    pub panel: bool,
    /// The mouse turns the camera (sets `SCARLETT_NATIVE_MOUSE=0` when off).
    pub mouse_look: bool,
    /// Allow VIper mods (`SCARLETT_ALLOW_MODDED=1`) and prefer `game_scarlett_master.viper`.
    pub allow_modded: bool,
    /// Selected VIper mod DLL filenames inside `<game_dir>/mods/` to link with `viper-patch`.
    #[serde(default)]
    pub viper_mods: Vec<String>,
    /// `borderless` (`SCARLETT_FULLSCREEN=1`) or `windowed`.
    pub window_mode: String,
    /// Save slot name (`SCARLETT_SAVE_SLOT`). Empty = the runtime's own.
    pub save_slot: String,
    /// The card to run on (`SCARLETT_ADAPTER`): its index or a piece of its name.
    pub adapter: String,
    pub log_level: String,
    /// Extra `NAME=VALUE` switches; `SCARLETT_` is prepended when missing.
    pub extra_settings: Vec<String>,
    /// Extra environment variables (`NAME=VALUE`) for the runtime process. Use for the
    /// Vulkan ICD on hybrid laptops (`VK_ICD_FILENAMES=…/nvidia_icd.x86_64.json`) or the
    /// vkd3d-proton workarounds (`VKD3D_DISABLE_EXTENSIONS=…`, `VKD3D_CONFIG=…`).
    pub extra_env: Vec<String>,
    /// The logo's colour palette (`T` modal). Saved here so the choice survives restarts.
    pub palette: ThemePalette,
    /// The logo animation (`T` modal).
    pub anim_mode: AnimMode,
    /// The logo animation speed: 0 slow, 1 normal, 2 fast (`T` modal).
    pub anim_speed: u8,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            fork: Fork::ScarlettPort,
            runtime_dir: String::new(),
            layer_exe: String::new(),
            darner_exe: String::new(),
            larp_exe: String::new(),
            fork_exes: BTreeMap::new(),
            game_dir: String::new(),
            streamline_dir: String::new(),
            wine: String::new(),
            prefix: String::new(),
            gamescope: false,
            auto_prepare: true,
            show_error_popups: true,
            display: DisplayOptions::default(),
            series_s: true,
            resolution: "1440".into(),
            dlss: "off".into(),
            dlss_model: String::new(),
            framegen: false,
            fg_times: 2,
            fg_type: "auto".into(),
            fps: 0,
            vram: "auto".into(),
            ray_tracing: false,
            panel: false,
            mouse_look: true,
            allow_modded: false,
            viper_mods: Vec::new(),
            window_mode: "borderless".into(),
            save_slot: String::new(),
            adapter: String::new(),
            log_level: "full".into(),
            extra_settings: Vec::new(),
            extra_env: Vec::new(),
            palette: ThemePalette::Sunset,
            anim_mode: AnimMode::Static,
            anim_speed: 1,
        }
    }
}

impl Prefs {
    /// Returns the configured executable path for `fork`.
    pub fn exe_for(&self, fork: Fork) -> &str {
        if fork == Fork::ScarlettPort {
            &self.layer_exe
        } else if fork == Fork::Darner {
            &self.darner_exe
        } else if fork == Fork::Larp {
            &self.larp_exe
        } else {
            self.fork_exes
                .get(fork.id())
                .map(String::as_str)
                .unwrap_or("")
        }
    }

    /// Returns the configured executable path for the active fork.
    pub fn active_exe_pref(&self) -> &str {
        self.exe_for(self.fork)
    }

    /// Selects `fork` and records its executable path (deriving `runtime_dir` when applicable).
    pub fn set_fork_exe(&mut self, fork: Fork, path: String) {
        self.fork = fork;
        let dir = Path::new(path.trim())
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fork == Fork::ScarlettPort {
            self.layer_exe = path;
            if !dir.is_empty() {
                self.runtime_dir = dir;
            }
        } else if fork == Fork::Darner {
            self.darner_exe = path;
        } else if fork == Fork::Larp {
            self.larp_exe = path;
        } else {
            self.fork_exes.insert(fork.id().to_string(), path);
        }
    }
}

pub fn discover_viper_mods(game_dir: &std::path::Path) -> Vec<String> {
    let mods_dir = game_dir.join("mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_str()?.to_string();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".dll") && lower != "viper_hotload.dll" {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    found.sort_by_key(|s| s.to_ascii_lowercase());
    found
}

pub fn config_root() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Some(path.join("victory-linux-suite"));
        }
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/victory-linux-suite"))
}

pub fn state_root() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_STATE_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Some(path.join("victory-linux-suite"));
        }
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state/victory-linux-suite"))
}

pub fn data_root() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Some(path.join("victory-linux-suite"));
        }
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/victory-linux-suite"))
}

fn prefs_path() -> Option<PathBuf> {
    config_root().map(|root| root.join("config.json"))
}

pub fn has_saved_prefs() -> bool {
    prefs_path().map(|p| p.is_file()).unwrap_or(false)
}

pub fn load_prefs() -> Prefs {
    let Some(path) = prefs_path() else {
        return Prefs::default();
    };
    let Ok(raw) = private_files::read_config(&path) else {
        return Prefs::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_prefs(prefs: &Prefs) -> Result<(), String> {
    let path = prefs_path().ok_or("cannot resolve the config directory")?;
    let root = path.parent().ok_or("invalid config path")?;
    private_files::directory(root).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(prefs).map_err(|e| e.to_string())?;
    private_files::write_config(&path, json.as_bytes()).map_err(|e| e.to_string())
}

/// A first-run default that works both for an existing `~/.wine` and for a
/// dedicated prefix created by this tool.
pub fn default_prefix() -> PathBuf {
    if let Ok(value) = env::var("WINEPREFIX") {
        if !value.trim().is_empty() {
            return crate::util::expand_path(&value);
        }
    }
    if let Some(data) = data_root() {
        let dedicated = data.join("prefix");
        if dedicated.join("system.reg").is_file() {
            return dedicated;
        }
    }
    if let Some(home) = env::var_os("HOME") {
        let wine = PathBuf::from(home).join(".wine");
        if wine.join("system.reg").is_file() {
            return wine;
        }
    }
    data_root()
        .map(|data| data.join("prefix"))
        .unwrap_or_else(|| PathBuf::from("/tmp/scarlett-prefix"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_without_losing_display_settings() {
        let prefs = Prefs {
            runtime_dir: "/games/scarlett".into(),
            layer_exe: "/games/scarlett/ScarlettPort-Runtime.exe".into(),
            game_dir: "/games/title".into(),
            gamescope: true,
            display: DisplayOptions {
                preset_idx: 1,
                ..DisplayOptions::default()
            },
            ..Prefs::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let back: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.layer_exe, prefs.layer_exe);
        assert_eq!(back.game_dir, prefs.game_dir);
        assert!(back.gamescope);
        assert_eq!(back.display, prefs.display);
    }

    #[test]
    fn theme_choice_round_trips_and_defaults_on_legacy_configs() {
        let prefs = Prefs {
            palette: ThemePalette::CyberNeon,
            anim_mode: AnimMode::Wave,
            anim_speed: 2,
            ..Prefs::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let back: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.palette, ThemePalette::CyberNeon);
        assert_eq!(back.anim_mode, AnimMode::Wave);
        assert_eq!(back.anim_speed, 2);
    }

    #[test]
    fn fork_exe_detection_and_switching_preserves_both_paths() {
        assert_eq!(
            Fork::from_exe_path(Path::new("/games/GTA6/darner.exe")),
            Some(Fork::Darner)
        );
        assert_eq!(
            Fork::from_exe_path(Path::new("/games/Larp/bin/larp.exe")),
            Some(Fork::Larp)
        );
        assert_eq!(
            Fork::from_exe_path(Path::new("/games/scarlett/ScarlettPort-Runtime.exe")),
            Some(Fork::ScarlettPort)
        );

        let mut prefs = Prefs::default();
        prefs.set_fork_exe(
            Fork::ScarlettPort,
            "/games/scarlett/ScarlettPort-Runtime.exe".into(),
        );
        prefs.set_fork_exe(Fork::Darner, "/games/GTA6/darner.exe".into());
        prefs.set_fork_exe(Fork::Larp, "/games/Larp/bin/larp.exe".into());
        assert_eq!(prefs.fork, Fork::Larp);
        assert_eq!(prefs.active_exe_pref(), "/games/Larp/bin/larp.exe");
        assert_eq!(prefs.darner_exe, "/games/GTA6/darner.exe");
        assert_eq!(prefs.layer_exe, "/games/scarlett/ScarlettPort-Runtime.exe");
        prefs.fork = Fork::ScarlettPort;
        assert_eq!(
            prefs.active_exe_pref(),
            "/games/scarlett/ScarlettPort-Runtime.exe"
        );

        // A config written before the theme existed still loads, with the defaults.
        let legacy: Prefs = serde_json::from_str("{\"dlss\":\"quality\"}").unwrap();
        assert_eq!(legacy.dlss, "quality");
        assert_eq!(legacy.palette, ThemePalette::Sunset);
        assert_eq!(legacy.anim_mode, AnimMode::Static);
        assert_eq!(legacy.anim_speed, 1);
    }

    #[test]
    fn defaults_match_the_engine() {
        let prefs = Prefs::default();
        assert!(prefs.series_s);
        assert_eq!(prefs.dlss, "off");
        assert_eq!(prefs.resolution, "1440");
        assert_eq!(prefs.window_mode, "borderless");
    }

    #[test]
    fn profile_names_are_sanitized() {
        assert_eq!(
            sanitize_profile_name("  My Build! ").as_deref(),
            Some("MyBuild")
        );
        assert_eq!(sanitize_profile_name(""), None);
        assert_eq!(sanitize_profile_name("../../etc"), None);
        assert_eq!(sanitize_profile_name("v0.6.0"), Some("v0.6.0".into()));
    }
}
