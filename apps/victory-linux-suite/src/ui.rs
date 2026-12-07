use crate::checks::{Check, Fix, Group, ScarlettPaths, Status, Summary};
use crate::config::{Prefs, Profile};
use crate::guard::{Finding, Severity as FindingSeverity};
use crate::host::{HostInfo, HostMetrics};
use crate::metrics::{LogLine, RunStats, Severity};
use crate::ops::{AgentActivity, AgentNext, AgentResult};
use crate::runner::DisplayOptions;
use crate::theme::{row_color, speed_label, AnimMode, ThemePalette};
use crate::util;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Monitor,
    Environment,
    Troubleshoot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalKind {
    None,
    Fork,
    Gamescope,
    ScarlettPort,
    ViperMods,
    Profiles,
    Settings,
    Browser,
    Help,
    ErrorAdvisory,
    PanicButton,
    ThemeFX,
}

/// Which path a Browser pick fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserTarget {
    LayerExe,
    GameDir,
    ScarlettPortDir,
    Wine,
    Prefix,
    StreamlineDir,
}

/// Whether a Browser pick updates the live prefs or the selected saved setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserOwner {
    Prefs,
    Profile,
}

impl BrowserTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::LayerExe => "layer executable",
            Self::GameDir => "game folder",
            Self::ScarlettPortDir => "runtime folder",
            Self::Wine => "Wine/Proton",
            Self::Prefix => "Wine prefix",
            Self::StreamlineDir => "Streamline folder",
        }
    }

    pub fn label_for(self, fork: crate::config::Fork) -> &'static str {
        match self {
            Self::LayerExe => fork.exe_name(),
            _ => self.label(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFilter {
    All,
    WarnErr,
    Metrics,
}

impl LogFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::WarnErr,
            Self::WarnErr => Self::Metrics,
            Self::Metrics => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::WarnErr => "WARN/ERR",
            Self::Metrics => "METRICS",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BrowserState {
    pub cwd: PathBuf,
    pub entries: Vec<BrowserEntry>,
    pub cursor: usize,
}

impl BrowserState {
    pub fn open(&mut self, current_exe: &str) {
        let start = if !current_exe.is_empty() {
            Path::new(current_exe)
                .parent()
                .map(Path::to_path_buf)
                .filter(|path| path.is_dir())
        } else {
            None
        }
        .or_else(|| std::env::var("HOME").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
        self.load_dir(start);
    }

    pub fn load_dir(&mut self, dir: PathBuf) {
        self.cwd = dir;
        self.entries.clear();
        self.cursor = 0;
        let mut dirs = Vec::new();
        let mut exes = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.cwd) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    dirs.push(BrowserEntry {
                        name,
                        path,
                        is_dir: true,
                    });
                } else if path
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.eq_ignore_ascii_case("exe"))
                    || path
                        .metadata()
                        .map(|meta| meta.permissions().mode() & 0o111 != 0)
                        .unwrap_or(false)
                {
                    exes.push(BrowserEntry {
                        name,
                        path,
                        is_dir: false,
                    });
                }
            }
        }
        dirs.sort_by_cached_key(|entry| entry.name.to_lowercase());
        exes.sort_by_cached_key(|entry| {
            let name = entry.name.to_lowercase();
            let forks = crate::config::Fork::all();
            let is_primary = forks.iter().any(|fork| {
                fork.spec()
                    .exe_names
                    .first()
                    .is_some_and(|primary| name == primary.to_lowercase())
            });
            let is_secondary = forks.iter().any(|fork| {
                fork.spec()
                    .exe_names
                    .iter()
                    .skip(1)
                    .any(|alt| name == alt.to_lowercase())
            });
            let priority = if is_primary {
                0
            } else if is_secondary {
                1
            } else {
                2
            };
            (priority, name)
        });
        self.entries.extend(dirs);
        self.entries.extend(exes);
    }
}

#[derive(Debug, Clone, Default)]
pub struct SettingsForm {
    pub layer_exe: String,
    pub game_dir: String,
    pub wine: String,
    pub prefix: String,
    pub streamline_dir: String,
}

impl SettingsForm {
    pub fn from_prefs(prefs: &Prefs, paths: &ScarlettPaths) -> Self {
        let active_exe = prefs.active_exe_pref();
        Self {
            layer_exe: if active_exe.trim().is_empty() {
                paths.layer_exe.to_string_lossy().into_owned()
            } else {
                active_exe.to_string()
            },
            game_dir: if prefs.game_dir.trim().is_empty() {
                paths
                    .game_dir
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                prefs.game_dir.clone()
            },
            wine: if prefs.wine.trim().is_empty() {
                paths.wine.clone()
            } else {
                prefs.wine.clone()
            },
            prefix: if prefs.prefix.trim().is_empty() {
                paths.prefix.to_string_lossy().into_owned()
            } else {
                prefs.prefix.clone()
            },
            streamline_dir: prefs.streamline_dir.clone(),
        }
    }

    pub fn field_mut(&mut self, index: usize) -> &mut String {
        match index {
            0 => &mut self.layer_exe,
            1 => &mut self.game_dir,
            2 => &mut self.wine,
            3 => &mut self.prefix,
            _ => &mut self.streamline_dir,
        }
    }

    pub fn label(index: usize) -> &'static str {
        match index {
            0 => "ScarlettPort-Runtime.exe",
            1 => "Game folder",
            2 => "Wine / Proton",
            3 => "Wine prefix",
            _ => "Streamline dir",
        }
    }

    /// One-line hint for the field under the cursor. [F2] opens the browser on
    /// that same field, where [Enter] picks a file and [Space] keeps a folder.
    pub fn hint(index: usize) -> &'static str {
        match index {
            0 => " Type a path, or press [F2] to browse for ScarlettPort-Runtime.exe.",
            1 => " Type the dump folder that holds game_scarlett_master.exe — or that .exe itself. [F2] to browse.",
            2 => " Type the wine binary or the Proton 'bin/wine' path, or press [F2] to browse.",
            3 => " Type the Wine prefix folder, or press [F2] to browse. Created on first launch.",
            _ => " Type the folder that holds sl.interposer.dll, or press [F2] to browse.",
        }
    }

    pub const FIELDS: usize = 5;

    pub fn apply(&self, prefs: &mut Prefs) {
        prefs.layer_exe = self.layer_exe.trim().to_owned();
        prefs.runtime_dir = Path::new(self.layer_exe.trim())
            .parent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        prefs.game_dir = self.game_dir.trim().to_owned();
        prefs.wine = self.wine.trim().to_owned();
        prefs.prefix = self.prefix.trim().to_owned();
        prefs.streamline_dir = self.streamline_dir.trim().to_owned();
    }
}

pub struct AppState {
    pub prefs: Prefs,
    pub paths: ScarlettPaths,
    pub checks: Vec<Check>,
    pub check_cursor: usize,
    pub findings: Vec<Finding>,
    pub finding_cursor: usize,
    pub tab: ActiveTab,
    pub modal: ModalKind,
    pub browser: BrowserState,
    pub settings: SettingsForm,
    pub settings_field: usize,
    pub host_info: HostInfo,
    pub host_metrics: HostMetrics,
    pub stats: RunStats,
    pub running: bool,
    pub status_text: String,
    pub agent_activity: Option<AgentActivity>,
    pub notice: String,
    pub elapsed_secs: u64,
    pub logs: Vec<LogLine>,
    pub log_filter: LogFilter,
    pub log_scroll: usize,
    pub env_busy: bool,
    pub env_progress: String,
    pub show_error_popups: bool,
    pub advisory_shown_this_run: bool,
    pub active_advisory: Option<Finding>,
    pub gamescope: bool,
    pub display: DisplayOptions,
    pub config_summary: Vec<(String, String)>,
    pub anim_tick: u64,
    /// The logo's look. Edited in the `T` modal, saved in the config file.
    pub palette: ThemePalette,
    pub anim_mode: AnimMode,
    pub anim_speed: u8,
    pub profiles: Vec<Profile>,
    pub profile_cursor: usize,
    pub fork_cursor: usize,
    pub profile_input: String,
    pub profile_naming: bool,
    pub browser_target: BrowserTarget,
    pub browser_owner: BrowserOwner,
    pub viper_mods_available: Vec<String>,
    pub viper_mod_cursor: usize,
}

impl AppState {
    pub fn summary(&self) -> Summary {
        crate::checks::summary(&self.checks)
    }

    pub fn active_check(&self) -> Option<&Check> {
        self.checks.get(self.check_cursor)
    }

    pub fn active_finding(&self) -> Option<&Finding> {
        self.findings.get(self.finding_cursor)
    }
}

const BG_PANEL: Color = Color::Rgb(12, 7, 18);
const BG_BAR: Color = Color::Rgb(24, 15, 33);
const BORDER_DIM: Color = Color::Rgb(59, 43, 79);
const TEXT_MAIN: Color = Color::Rgb(245, 241, 251);
const TEXT_MUTED: Color = Color::Rgb(167, 139, 186);
const PINK: Color = Color::Rgb(255, 42, 133);
const CYAN: Color = Color::Rgb(0, 240, 255);
const PURPLE: Color = Color::Rgb(168, 85, 247);
const GREEN: Color = Color::Rgb(0, 255, 159);
const AMBER: Color = Color::Rgb(255, 184, 0);
const RED: Color = Color::Rgb(255, 51, 102);
const BLUE: Color = Color::Rgb(56, 189, 248);

fn status_color(status: Status) -> Color {
    match status {
        Status::Pass => GREEN,
        Status::Warn => AMBER,
        Status::Fail => RED,
        Status::Deferred => CYAN,
        Status::Skipped => TEXT_MUTED,
    }
}

fn finding_color(severity: FindingSeverity) -> Color {
    match severity {
        FindingSeverity::Tip => BLUE,
        FindingSeverity::Warn => AMBER,
        FindingSeverity::Error => RED,
    }
}

/// The banner's accent colour (top of the logo / primary highlights).
fn accent(app: &AppState) -> Color {
    app.palette.colors()[0]
}

fn gauge_bar(pct: u64, width: usize) -> String {
    let filled = ((pct.min(100) * width as u64) / 100) as usize;
    format!(
        "[{}{}]",
        "█".repeat(filled),
        "·".repeat(width.saturating_sub(filled))
    )
}

pub fn draw(f: &mut Frame, app: &AppState, can_preview: bool, show_paths: bool) {
    let area = f.area();
    if compact(area) {
        f.render_widget(
            Paragraph::new(
                "Resize to at least 72 × 30. victory-linux-suite needs room for the environment report. Ctrl+C quits.",
            )
            .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [banner, body, footer] = Layout::vertical([
        Constraint::Length(6),
        Constraint::Min(10),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_banner(f, banner, app);

    let sidebar_width = if area.width >= 112 {
        32
    } else if area.width >= 88 {
        28
    } else {
        0
    };
    let [sidebar, stage] =
        Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Fill(1)]).areas(body);
    if sidebar.width > 0 {
        draw_sidebar(f, sidebar, app);
    }

    let [session_bar, main] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(6)]).areas(stage);
    draw_session_bar(f, session_bar, app);

    match app.tab {
        ActiveTab::Monitor => draw_monitor(f, main, app, can_preview, show_paths),
        ActiveTab::Environment => draw_environment(f, main, app),
        ActiveTab::Troubleshoot => draw_troubleshoot(f, main, app),
    }

    draw_footer(f, footer, app);

    match app.modal {
        ModalKind::None => {}
        ModalKind::Fork => draw_fork_modal(f, area, app),
        ModalKind::Gamescope => draw_gamescope_modal(f, area, app),
        ModalKind::ScarlettPort => draw_scarlett_modal(f, area, app),
        ModalKind::ViperMods => draw_viper_mods_modal(f, area, app),
        ModalKind::Profiles => draw_profiles_modal(f, area, app),
        ModalKind::Settings => draw_settings_modal(f, area, app),
        ModalKind::Browser => draw_browser_modal(f, area, app),
        ModalKind::Help => draw_help_modal(f, area),
        ModalKind::ErrorAdvisory => draw_error_modal(f, area, app),
        ModalKind::PanicButton => draw_panic_modal(f, area, app),
        ModalKind::ThemeFX => draw_theme_modal(f, area, app),
    }
}

pub fn compact(area: Rect) -> bool {
    area.width < 72 || area.height < 30
}

fn draw_banner(f: &mut Frame, area: Rect, app: &AppState) {
    // Colours come from the saved theme; the animation is driven by anim_tick.
    let row = |i: usize| row_color(app.palette, app.anim_mode, app.anim_speed, app.anim_tick, i);
    let bold = |c: Color| Style::default().fg(c).add_modifier(Modifier::BOLD);
    // The wordmark reads VICTORY: the "VI" takes the theme palette, "CTORY" stays in muted
    // greys. ScarlettPort is a fork of that engine, so the launcher is named for the fork.
    let grey = [
        Color::Rgb(84, 92, 108),
        Color::Rgb(70, 78, 92),
        Color::Rgb(58, 65, 78),
        Color::Rgb(46, 52, 64),
        Color::Rgb(36, 41, 52),
    ];
    let dim = |i: usize| Style::default().fg(grey[i]);
    let lines = vec![
        Line::from(vec![
            Span::styled("██▄   ▄██ ██", bold(row(0))),
            Span::raw("   "),
            Span::styled("▄████ ████████ ▄████▄  ██████▄ ▀██   ██▀", dim(0)),
        ]),
        Line::from(vec![
            Span::styled(" ███▄███  ██", bold(row(1))),
            Span::raw("  "),
            Span::styled("███      ███   ███  ███ ███  ███  ███ ███ ", dim(1)),
        ]),
        Line::from(vec![
            Span::styled("  █████   ██", bold(row(2))),
            Span::raw("  "),
            Span::styled("███      ███   ███  ███ ██████▀    █████  ", dim(2)),
        ]),
        Line::from(vec![
            Span::styled("   ███    ██", bold(row(3))),
            Span::raw("  "),
            Span::styled("███▄     ███   ███  ███ ███  ██▄    ███   ", dim(3)),
        ]),
        Line::from(vec![
            Span::styled("    ▀     ██", bold(row(4))),
            Span::raw("   "),
            Span::styled("▀████   ███    ▀████▀  ███  ███    ███   ", dim(4)),
        ]),
        Line::from(vec![
            Span::styled("glitchwd's VIctory Linux Suite", bold(row(0))),
            Span::styled(
                format!("  //  {}  //  ", app.prefs.fork.label()),
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled(
                concat!("v", env!("CARGO_PKG_VERSION")),
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            ),
        ]),
    ];

    if area.width >= 112 {
        let [logo, status] =
            Layout::horizontal([Constraint::Min(70), Constraint::Length(42)]).areas(area);
        f.render_widget(Paragraph::new(lines), logo);
        draw_status_card(f, status, app);
    } else {
        f.render_widget(Paragraph::new(lines), area);
    }
}

fn draw_status_card(f: &mut Frame, area: Rect, app: &AppState) {
    let summary = app.summary();
    let (state_col, state_text) = if app.running {
        (GREEN, "● RUNNING")
    } else if app.env_busy {
        (CYAN, "◌ PREPARING")
    } else {
        (AMBER, "◆ STANDBY")
    };
    let env_color = if summary.required_fail > 0 {
        RED
    } else if summary.attention() > 0 {
        AMBER
    } else {
        GREEN
    };
    let (fit_badge, fit_color, fit_detail) = hardware_headroom(app);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(if app.running { GREEN } else { PINK }))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " SESSION ",
            Style::default()
                .bg(PINK)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!(" {state_text}"),
                Style::default().fg(state_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  │  ", Style::default().fg(BORDER_DIM)),
            Span::styled(
                format!(
                    "ENV {}/{}",
                    summary.pass + summary.deferred + summary.skipped,
                    summary.total
                ),
                Style::default().fg(env_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  │  ", Style::default().fg(BORDER_DIM)),
            Span::styled(
                app.prefs.fork.label(),
                Style::default()
                    .fg(if app.paths.layer_exe.is_file() {
                        CYAN
                    } else {
                        RED
                    })
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!(" {fit_badge}"),
                Style::default().fg(fit_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  ({fit_detail})"), Style::default().fg(TEXT_MUTED)),
        ]),
        Line::from(Span::styled(
            format!(
                " {}",
                if app.host_info.gpu.is_empty() {
                    "GPU not reported".into()
                } else {
                    app.host_info.gpu.clone()
                }
            ),
            Style::default().fg(TEXT_MAIN),
        )),
        Line::from(Span::styled(
            format!(
                " {}  ·  {}",
                app.paths.wine_label,
                if app.gamescope {
                    "Gamescope"
                } else {
                    "Wine direct"
                }
            ),
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn hardware_headroom(app: &AppState) -> (&'static str, Color, String) {
    let vram = app
        .host_metrics
        .vram_total_mib
        .or(app.host_info.vram_total_mib)
        .unwrap_or(0);
    let ram_gib = app.host_metrics.ram_total_mib as f64 / 1024.0;
    let vram_ok = vram >= 8192;
    let ram_ok = ram_gib >= 15.0;
    let (badge, color) = match (vram_ok, ram_ok) {
        _ if vram == 0 || ram_gib == 0.0 => ("FIT: UNKNOWN", TEXT_MUTED),
        (true, true) => ("FIT: OK", GREEN),
        (false, true) => ("FIT: TIGHT VRAM", AMBER),
        _ => ("FIT: LOW SPEC", RED),
    };
    let detail = format!(
        "VRAM {}G · RAM {:.0}G",
        if vram > 0 {
            format!("{:.0}", vram as f64 / 1024.0)
        } else {
            "?".into()
        },
        ram_gib
    );
    (badge, color, detail)
}

fn draw_sidebar(f: &mut Frame, area: Rect, app: &AppState) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(PURPLE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " WORKSPACE ",
            Style::default()
                .bg(PURPLE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let nav = |key: &str, label: &str, active: bool, accent: Color| -> Line<'static> {
        if active {
            Line::from(vec![
                Span::styled(
                    "▌ ",
                    Style::default().fg(accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("[{key}] "),
                    Style::default().fg(accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    label.to_string(),
                    Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
                ),
            ])
        } else {
            Line::from(vec![
                Span::raw("  "),
                Span::styled(format!("[{key}] "), Style::default().fg(TEXT_MUTED)),
                Span::styled(label.to_string(), Style::default().fg(TEXT_MUTED)),
            ])
        }
    };

    let summary = app.summary();
    let game = app
        .paths
        .game_dir
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("not selected")
        .to_owned();
    let gpu_pct = app.host_metrics.gpu_util.unwrap_or(0) as u64;
    let ram_pct = app
        .host_metrics
        .ram_used_mib
        .saturating_mul(100)
        .checked_div(app.host_metrics.ram_total_mib)
        .unwrap_or(0);

    let mut lines = vec![
        Line::from(Span::styled(
            "NAVIGATION",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        nav("1", "Monitor", app.tab == ActiveTab::Monitor, CYAN),
        nav("2", "Environment", app.tab == ActiveTab::Environment, PINK),
        nav(
            "3",
            "Troubleshoot",
            app.tab == ActiveTab::Troubleshoot,
            AMBER,
        ),
        Line::from(""),
        Line::from(Span::styled(
            "LAUNCH CONTEXT",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("Game    ", Style::default().fg(TEXT_MUTED)),
            Span::styled(game, Style::default().fg(TEXT_MAIN)),
        ]),
        Line::from(vec![
            Span::styled("Runtime ", Style::default().fg(TEXT_MUTED)),
            Span::styled(app.paths.wine_label.clone(), Style::default().fg(CYAN)),
        ]),
        Line::from(vec![
            Span::styled("Mode    ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                if app.gamescope {
                    "Gamescope"
                } else {
                    "Wine direct"
                },
                Style::default().fg(PURPLE),
            ),
        ]),
        Line::from(vec![
            Span::styled("Env     ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                format!(
                    "{} pass · {} warn · {} fail",
                    summary.pass, summary.warn, summary.fail
                ),
                Style::default().fg(if summary.required_fail > 0 {
                    RED
                } else {
                    GREEN
                }),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "HOST VITALS",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("GPU ", Style::default().fg(TEXT_MUTED)),
            Span::styled(gauge_bar(gpu_pct, 10), Style::default().fg(PURPLE)),
            Span::styled(format!(" {:>3}%", gpu_pct), Style::default().fg(TEXT_MAIN)),
        ]),
        Line::from(vec![
            Span::styled("RAM ", Style::default().fg(TEXT_MUTED)),
            Span::styled(gauge_bar(ram_pct, 10), Style::default().fg(BLUE)),
            Span::styled(format!(" {:>3}%", ram_pct), Style::default().fg(TEXT_MAIN)),
        ]),
        Line::from(Span::styled(
            format!(
                "Temp {}°C · VRAM {}M",
                app.host_metrics
                    .gpu_temp
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".into()),
                app.host_metrics
                    .vram_total_mib
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".into()),
            ),
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "ACTIONS",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        action_line(
            "S",
            if app.running {
                "Stop session"
            } else {
                "Launch session"
            },
            CYAN,
        ),
        action_line("P", "Prepare environment", PINK),
        action_line("F", &format!("Fork: {}", app.prefs.fork.label()), CYAN),
        action_line("K", &format!("{} settings", app.prefs.fork.label()), GREEN),
        action_line(
            "M",
            if app.prefs.allow_modded {
                "VIper mods: ON"
            } else {
                "VIper mods: OFF"
            },
            if app.prefs.allow_modded {
                GREEN
            } else {
                TEXT_MUTED
            },
        ),
        action_line(
            "V",
            &format!("VIper mod list ({} active)", app.prefs.viper_mods.len()),
            CYAN,
        ),
        action_line("B", "Loadout (full presets)", CYAN),
        action_line("I", "Paths (game / Wine / prefix)", PURPLE),
        action_line("G", "Gamescope", AMBER),
        action_line("?", "Help", TEXT_MUTED),
        action_line("Q", "Quit", RED),
    ];
    if app.config_summary.len() > 1 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "VICTORY CONFIG",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )));
        for (key, value) in app.config_summary.iter().take(5) {
            lines.push(Line::from(vec![
                Span::styled(format!("{key:<8}"), Style::default().fg(TEXT_MUTED)),
                Span::styled(value.clone(), Style::default().fg(TEXT_MAIN)),
            ]));
        }
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn action_line(key: &str, label: &str, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("[{key}] "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(label.to_string(), Style::default().fg(TEXT_MAIN)),
    ])
}

fn draw_session_bar(f: &mut Frame, area: Rect, app: &AppState) {
    let summary = app.summary();
    let ready = summary.required_fail == 0;
    let (badge, color) = if ready {
        ("READY", GREEN)
    } else {
        ("NOT READY", RED)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(color))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " PREFLIGHT ",
            Style::default()
                .bg(color)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let left = vec![
        Span::styled(
            format!(" {badge} "),
            Style::default()
                .bg(color)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "  ✓{}  !{}  ✗{}  …{}   required blockers: {}",
                summary.pass, summary.warn, summary.fail, summary.deferred, summary.required_fail
            ),
            Style::default().fg(TEXT_MAIN),
        ),
        Span::styled("   │   ", Style::default().fg(BORDER_DIM)),
        Span::styled(
            format!(
                "{} {}  ·  {}  ·  {}",
                app.prefs.fork.label(),
                app.paths
                    .layer_exe
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("not found"),
                app.paths.wine_label,
                if app.gamescope {
                    "Gamescope"
                } else {
                    "Wine direct"
                }
            ),
            Style::default().fg(TEXT_MUTED),
        ),
    ];
    let line = if app.env_busy {
        Line::from(vec![
            Span::styled(
                format!(" ◌ {} ", spinner(app.anim_tick)),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(app.env_progress.clone(), Style::default().fg(TEXT_MAIN)),
        ])
    } else {
        Line::from(left)
    };
    f.render_widget(Paragraph::new(line).block(block), area);
}

fn spinner(tick: u64) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[(tick as usize / 2) % FRAMES.len()]
}

fn draw_monitor(f: &mut Frame, area: Rect, app: &AppState, can_preview: bool, show_paths: bool) {
    let rows = Layout::vertical([Constraint::Length(9), Constraint::Min(5)]).split(area);
    let cards =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).split(rows[0]);

    let fps_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(CYAN))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " VICTORY // FRAME RATE ",
            Style::default()
                .bg(CYAN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let fps_inner = fps_block.inner(cards[0]);
    f.render_widget(fps_block, cards[0]);
    let fps_split = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(3),
    ])
    .split(fps_inner);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "  FRAME RATE — live from the runtime's log",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                format!(" {} sample(s) this session", app.stats.fps.count),
                Style::default().fg(CYAN),
            )),
        ]),
        fps_split[0],
    );
    let fps_last = app
        .stats
        .fps
        .last
        .map(|value| format!("{value:.1}"))
        .unwrap_or_else(|| "-".into());
    let fps_avg = if app.stats.fps.count > 0 {
        format!("{:.1}", app.stats.fps.avg())
    } else {
        "-".into()
    };
    let frame_last = app
        .stats
        .frame_time
        .last
        .map(|value| format!("{value:.2}"))
        .unwrap_or_else(|| "-".into());
    let minutes = app.elapsed_secs / 60;
    let seconds = app.elapsed_secs % 60;
    let stats_lines = vec![
        Line::from(vec![
            Span::styled("FPS ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                fps_last,
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" (avg {fps_avg})  "),
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled("ms/f ", Style::default().fg(TEXT_MUTED)),
            Span::styled(frame_last, Style::default().fg(TEXT_MAIN)),
            Span::styled(
                format!("  [{minutes:02}:{seconds:02}]"),
                Style::default().fg(BLUE),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("WARN {}  ", app.stats.warnings),
                Style::default().fg(AMBER),
            ),
            Span::styled(
                format!("ERR {}  ", app.stats.errors),
                Style::default().fg(RED),
            ),
            Span::styled(
                format!(
                    "Drops {}",
                    app.stats
                        .dropped
                        .map(|value| format!("{value:.0}"))
                        .unwrap_or_else(|| "-".into())
                ),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(Span::styled(
            if app.stats.phase.is_empty() {
                "Preload: idle".to_string()
            } else {
                let pct = app
                    .stats
                    .phase_current
                    .saturating_mul(100)
                    .checked_div(app.stats.phase_total)
                    .unwrap_or(0)
                    .min(100);
                format!(
                    "{}  {}  {}",
                    app.stats.phase,
                    gauge_bar(pct, 12),
                    app.stats.phase_detail
                )
            },
            Style::default().fg(if app.stats.phase.is_empty() {
                TEXT_MUTED
            } else {
                PURPLE
            }),
        )),
    ];
    f.render_widget(Paragraph::new(stats_lines), fps_split[2]);

    let gpu_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(PURPLE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " HOST // GPU LOAD ",
            Style::default()
                .bg(PURPLE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let gpu_inner = gpu_block.inner(cards[1]);
    f.render_widget(gpu_block, cards[1]);
    let gpu_split = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Min(3),
    ])
    .split(gpu_inner);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "  GPU UTILIZATION (0-100%)",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                format!(
                    " {}%",
                    app.host_metrics
                        .gpu_util
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "-".into())
                ),
                Style::default().fg(PURPLE),
            )),
        ]),
        gpu_split[0],
    );
    let metrics = &app.host_metrics;
    f.render_widget(
        Paragraph::new(vec![
            Line::from(format!(
                "{} {}% · {}°C",
                if metrics.gpu_vendor.is_empty() {
                    "GPU"
                } else {
                    metrics.gpu_vendor
                },
                metrics
                    .gpu_util
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".into()),
                metrics
                    .gpu_temp
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "-".into()),
            )),
            Line::from(Span::styled(
                format!(
                    "ScarlettPort VRAM {}/{} MiB · RAM {}/{} MiB",
                    app.stats
                        .vram_used
                        .map(|value| format!("{value:.0}"))
                        .unwrap_or_else(|| "-".into()),
                    app.stats
                        .vram_budget
                        .map(|value| format!("{value:.0}"))
                        .unwrap_or_else(|| "-".into()),
                    metrics.ram_used_mib,
                    metrics.ram_total_mib,
                ),
                Style::default().fg(TEXT_MUTED),
            )),
        ]),
        gpu_split[2],
    );

    let visible: Vec<&LogLine> = app
        .logs
        .iter()
        .filter(|line| match app.log_filter {
            LogFilter::All => true,
            LogFilter::WarnErr => line.severity != Severity::Info,
            LogFilter::Metrics => line.is_metric,
        })
        .collect();
    let scroll_marker = if app.log_scroll > 0 {
        format!(" ▲{} ", app.log_scroll.min(app.logs.len()))
    } else {
        " ".into()
    };
    let mut log_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(GREEN))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            format!(
                " LOG STREAM // {} ({} lines){}",
                app.log_filter.label(),
                visible.len(),
                scroll_marker,
            ),
            Style::default()
                .bg(GREEN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let mut hint = String::from(" [C] copy all · [↑/↓ PgUp/PgDn Home/End] scroll ");
    if can_preview && visible.iter().any(|line| line.preview().is_some()) {
        hint.push_str(if show_paths {
            "· release Ctrl+P "
        } else {
            "· hold Ctrl+P "
        });
    }
    log_block = log_block.title_bottom(
        Line::from(Span::styled(hint, Style::default().fg(TEXT_MUTED))).right_aligned(),
    );
    let mut entries: Vec<(&LogLine, usize)> = Vec::new();
    for line in visible {
        if !show_paths && line.path_hidden {
            if let Some((previous, count)) = entries.last_mut() {
                if previous.path_hidden && previous.severity == line.severity {
                    *count += 1;
                    continue;
                }
            }
        }
        entries.push((line, 1));
    }
    let height = usize::from(log_block.inner(rows[1]).height);
    let end = entries
        .len()
        .saturating_sub(app.log_scroll.min(entries.len().saturating_sub(1)));
    let start = end.saturating_sub(height);
    let log_lines: Vec<Line> = if entries.is_empty() {
        let hint = if app.env_busy {
            format!(
                "  Preparing environment: {}   (do not close)",
                if app.env_progress.is_empty() {
                    "starting…"
                } else {
                    &app.env_progress
                }
            )
        } else {
            "  Press [S] to launch ScarlettPort. Logs follow the runtime's stdout and its log file."
                .to_string()
        };
        vec![Line::from(Span::styled(
            hint,
            Style::default().fg(if app.env_busy { CYAN } else { TEXT_MUTED }),
        ))]
    } else {
        entries[start..end]
            .iter()
            .map(|(line, count)| {
                let (tag, color) = match line.severity {
                    Severity::Error => ("ERR ", RED),
                    Severity::Warning => ("WRN ", AMBER),
                    Severity::Info => ("INF ", TEXT_MUTED),
                };
                let preview = if show_paths { line.preview() } else { None };
                let text = if *count > 1 {
                    format!("{} ×{count}", line.text)
                } else {
                    preview.unwrap_or(&line.text).to_owned()
                };
                let text_color = if line.path_hidden && preview.is_none() {
                    TEXT_MUTED
                } else if line.severity == Severity::Info {
                    TEXT_MAIN
                } else {
                    color
                };
                Line::from(vec![
                    Span::styled(tag, Style::default().fg(color).add_modifier(Modifier::BOLD)),
                    Span::styled(text, Style::default().fg(text_color)),
                ])
            })
            .collect()
    };
    f.render_widget(
        Paragraph::new(log_lines)
            .block(log_block)
            .wrap(Wrap { trim: false }),
        rows[1],
    );
}

fn draw_environment(f: &mut Frame, area: Rect, app: &AppState) {
    let rows = Layout::vertical([
        Constraint::Length(7),
        Constraint::Length(3),
        Constraint::Min(4),
        Constraint::Length(5),
    ])
    .split(area);

    let paths_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(PURPLE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " PATHS ",
            Style::default()
                .bg(PURPLE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let paths_lines = vec![
        path_line("Layer", &util::display_path(&app.paths.layer_exe)),
        path_line(
            "Wine",
            &format!(
                "{}  ·  {}",
                app.paths.wine_label,
                util::display_path(Path::new(&app.paths.wine))
            ),
        ),
        path_line("Prefix", &util::display_path(&app.paths.prefix)),
        path_line("Layer dir", &util::display_path(&app.paths.runtime_dir)),
        path_line(
            "Game",
            &app.paths
                .game_exe
                .as_ref()
                .map(|path| util::display_path(path))
                .or_else(|| {
                    app.paths
                        .game_dir
                        .as_ref()
                        .map(|path| util::display_path(path))
                })
                .unwrap_or_else(|| "not selected yet".into()),
        ),
    ];
    f.render_widget(Paragraph::new(paths_lines).block(paths_block), rows[0]);

    let summary = app.summary();
    let summary_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if summary.required_fail > 0 {
            RED
        } else {
            GREEN
        }))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " ENVIRONMENT ",
            Style::default()
                .bg(PINK)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let summary_line = Line::from(vec![
        Span::styled(
            format!("  ✓ {} PASS   ", summary.pass),
            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("! {} WARN   ", summary.warn),
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("✗ {} FAIL   ", summary.fail),
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("… {} WAIT   ", summary.deferred),
            Style::default().fg(CYAN),
        ),
        Span::styled("│  ", Style::default().fg(BORDER_DIM)),
        Span::styled(
            if app.env_busy {
                format!("[P] preparing: {}", app.env_progress)
            } else if summary.required_fail > 0 {
                "[P] prepare all  ·  [Enter] fix selected".into()
            } else {
                "Required dependencies are ready. [Enter] fix optional items.".into()
            },
            Style::default().fg(TEXT_MAIN),
        ),
    ]);
    f.render_widget(Paragraph::new(summary_line).block(summary_block), rows[1]);

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BLUE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " DEPENDENCY AUDIT ",
            Style::default()
                .bg(BLUE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let list_inner = list_block.inner(rows[2]);
    let inner_height = list_inner.height as usize;
    f.render_widget(list_block, rows[2]);

    let mut row_map: Vec<(Option<Group>, usize)> = Vec::new();
    let mut current_group: Option<Group> = None;
    for (index, check) in app.checks.iter().enumerate() {
        if current_group != Some(check.group) {
            row_map.push((Some(check.group), index));
            current_group = Some(check.group);
        }
        row_map.push((None, index));
    }
    let selected_row = row_map
        .iter()
        .position(|(group, index)| group.is_none() && *index == app.check_cursor)
        .unwrap_or(0);
    let start = selected_row.saturating_sub(inner_height.saturating_sub(2) / 2);
    let end = (start + inner_height).min(row_map.len());
    let mut list_lines = Vec::new();
    for (group, index) in row_map[start..end].iter().copied() {
        if let Some(group) = group {
            list_lines.push(Line::from(Span::styled(
                format!("  {}", group.label()),
                Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
            )));
            continue;
        }
        let check = &app.checks[index];
        let selected = index == app.check_cursor;
        let status_color = status_color(check.status);
        let marker = if selected { "▌ " } else { "  " };
        let fix_badge = if check.fix.is_some() && check.status.needs_attention() {
            " [FIX]"
        } else {
            ""
        };
        let line = Line::from(vec![
            Span::styled(marker, Style::default().fg(CYAN)),
            Span::styled(
                format!("{} ", check.status.glyph()),
                Style::default()
                    .fg(status_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<24}", check.title),
                if selected {
                    Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(TEXT_MAIN)
                },
            ),
            Span::styled(check.detail.clone(), Style::default().fg(TEXT_MUTED)),
            Span::styled(
                fix_badge,
                Style::default().fg(PINK).add_modifier(Modifier::BOLD),
            ),
        ]);
        if selected {
            list_lines.push(line.style(Style::default().bg(Color::Rgb(43, 22, 55))));
        } else {
            list_lines.push(line);
        }
    }
    f.render_widget(Paragraph::new(list_lines), list_inner);

    let detail_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_DIM))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " SELECTED CHECK ",
            Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
        ));
    let detail_lines = if let Some(check) = app.active_check() {
        let fix = match &check.fix {
            Some(Fix::Auto(action)) => format!("[Enter] {}", action.label()),
            Some(Fix::Terminal(command)) => format!("[Enter] open terminal: {command}"),
            Some(Fix::Manual(text)) => format!("[Enter] {text}"),
            None if check.status == Status::Pass => "No action required.".into(),
            None => "No automatic fix; follow the hint.".into(),
        };
        vec![
            Line::from(vec![
                Span::styled(
                    format!(" {} {} ", check.status.glyph(), check.status.label()),
                    Style::default()
                        .bg(status_color(check.status))
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  {}", check.title),
                    Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    if check.required {
                        "  · required"
                    } else {
                        "  · optional"
                    },
                    Style::default().fg(TEXT_MUTED),
                ),
            ]),
            Line::from(Span::styled(
                format!(" {}", check.detail),
                Style::default().fg(TEXT_MAIN),
            )),
            Line::from(Span::styled(
                format!(" {}", check.hint),
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                format!(" {fix}"),
                Style::default().fg(if check.fix.is_some() {
                    PINK
                } else {
                    TEXT_MUTED
                }),
            )),
        ]
    } else {
        vec![Line::from(Span::styled(
            "No checks loaded.",
            Style::default().fg(TEXT_MUTED),
        ))]
    };
    f.render_widget(
        Paragraph::new(detail_lines)
            .wrap(Wrap { trim: false })
            .block(detail_block),
        rows[3],
    );
}

fn path_line(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<10}"), Style::default().fg(TEXT_MUTED)),
        Span::styled(value.to_owned(), Style::default().fg(TEXT_MAIN)),
    ])
}

fn draw_troubleshoot(f: &mut Frame, area: Rect, app: &AppState) {
    let [findings_area, agent_area] =
        Layout::vertical([Constraint::Min(8), Constraint::Length(6)]).areas(area);
    let columns = Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)])
        .split(findings_area);
    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(AMBER))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            format!(" TROUBLESHOOTING // {} FINDINGS ", app.findings.len()),
            Style::default()
                .bg(AMBER)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let list_inner = list_block.inner(columns[0]);
    f.render_widget(list_block, columns[0]);
    let height = list_inner.height as usize;
    let start = app
        .finding_cursor
        .saturating_sub(height.saturating_sub(2) / 2);
    let end = (start + height).min(app.findings.len());
    let list_lines = if app.findings.is_empty() {
        vec![
            Line::from(Span::styled(
                "  No blockers detected.",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "  Launch ScarlettPort with [S]. The guard watches the log stream and host vitals.",
                Style::default().fg(TEXT_MUTED),
            )),
        ]
    } else {
        app.findings[start..end]
            .iter()
            .enumerate()
            .map(|(offset, finding)| {
                let index = start + offset;
                let selected = index == app.finding_cursor;
                let color = finding_color(finding.severity);
                let marker = if selected { "▌ " } else { "  " };
                let line = Line::from(vec![
                    Span::styled(marker, Style::default().fg(CYAN)),
                    Span::styled(
                        format!("[{}] ", finding.severity.label()),
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(finding.title.clone(), Style::default().fg(TEXT_MAIN)),
                ]);
                if selected {
                    line.style(Style::default().bg(Color::Rgb(43, 22, 55)))
                } else {
                    line
                }
            })
            .collect()
    };
    f.render_widget(Paragraph::new(list_lines), list_inner);

    let detail_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_DIM))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " FIX / NEXT STEP ",
            Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
        ));
    let mut detail = Vec::new();
    if let Some(finding) = app.active_finding() {
        detail.push(Line::from(Span::styled(
            format!(" {} {}", finding.severity.label(), finding.title),
            Style::default()
                .fg(finding_color(finding.severity))
                .add_modifier(Modifier::BOLD),
        )));
        detail.push(Line::from(""));
        detail.extend(
            wrap_text(&finding.hint, 42)
                .into_iter()
                .map(|text| Line::from(Span::styled(text, Style::default().fg(TEXT_MAIN)))),
        );
        if finding.check_id.is_some() {
            detail.push(Line::from(""));
            detail.push(Line::from(Span::styled(
                " Press [2] to open Environment and run the fix.",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            )));
        }
    } else {
        detail.extend([
            Line::from(Span::styled(
                " All clear.",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "The guard checks the Wine runtime, VKD3D-Proton, D3DCompiler, the layer, AVX2, RAM, VRAM and the log stream.",
                Style::default().fg(TEXT_MUTED),
            )),
        ]);
    }
    detail.push(Line::from(""));
    detail.push(Line::from(Span::styled(
        " COMMON FIXES",
        Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
    )));
    for line in [
        "• Layer exits c0000135 → [P] stage Wine vkd3d libs",
        "• d3d12.dll / device lost → [P] VKD3D-Proton",
        "• d3dcompiler_47 missing → [P] D3DCompiler 47",
        "• Pipeline rejected → update the GPU driver",
        "• Stutter on first run → [P] shaders & pipelines",
        "• Out of memory → Series S / more swap",
    ] {
        detail.push(Line::from(Span::styled(
            format!(" {line}"),
            Style::default().fg(TEXT_MUTED),
        )));
    }
    f.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: false })
            .block(detail_block),
        columns[1],
    );

    draw_agent_session(f, agent_area, app);
}

/// The compact local-agent session view: phase, current action, outcome and the
/// next step — all fixed labels mapped from allowlisted codes.
fn draw_agent_session(f: &mut Frame, area: Rect, app: &AppState) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BLUE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " AGENT SESSION ",
            Style::default()
                .bg(BLUE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let lines = match &app.agent_activity {
        Some(agent) => {
            let row = |label: &str, value: &str, color: Color| -> Line<'static> {
                Line::from(vec![
                    Span::styled(
                        format!(" {label:<7}"),
                        Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(value.to_owned(), Style::default().fg(color)),
                ])
            };
            let result_color = match agent.result {
                Some(AgentResult::Ready | AgentResult::Done) => GREEN,
                Some(AgentResult::Warning) => AMBER,
                Some(AgentResult::Blocked) => CYAN,
                None => TEXT_MUTED,
            };
            vec![
                row("PHASE", agent.phase.label(), CYAN),
                row("NOW", agent.doing.label(), TEXT_MAIN),
                row(
                    "RESULT",
                    agent.result.map_or("—", AgentResult::label),
                    result_color,
                ),
                row("NEXT", agent.next.map_or("—", AgentNext::label), TEXT_MUTED),
            ]
        }
        None => vec![
            Line::from(Span::styled(
                " No local agent is reporting right now.",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                " Agents post allowlisted progress codes — see the README agent handoff.",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                " Updates older than two minutes expire; paths, logs and free text never render.",
                Style::default().fg(TEXT_MUTED),
            )),
        ],
    };
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.len() + 1 + word.len() > width {
            lines.push(current);
            current = String::new();
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn draw_footer(f: &mut Frame, area: Rect, app: &AppState) {
    let agent = app.agent_activity.as_ref();
    let line = if !app.notice.is_empty() {
        let notice = format!(" ▸ {}", app.notice);
        let mut spans = Vec::new();
        match agent {
            Some(agent) => {
                // The agent status shares the warning line, in white text;
                // the normal notice keeps its colour and is trimmed to fit.
                let status = format!("AGENT {} · {}", agent.phase.label(), agent.doing.label());
                let budget = (area.width as usize)
                    .saturating_sub(status.chars().count() + 6)
                    .max(3);
                spans.push(Span::styled(
                    fit_text(&notice, budget),
                    Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled("  │  ", Style::default().fg(BORDER_DIM)));
                spans.push(Span::styled(
                    status,
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            None => spans.push(Span::styled(
                notice,
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            )),
        }
        Line::from(spans)
    } else if let Some(agent) = agent {
        Line::from(vec![
            Span::styled(
                " ▸ AGENT",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {} · {}", agent.phase.label(), agent.doing.label()),
                Style::default().fg(Color::White),
            ),
        ])
    } else {
        let text = match app.tab {
            ActiveTab::Monitor => {
                " [1] Monitor  [2] Env  [3] Troubleshoot  [S] Launch/Stop  [F] Fork  [P] Prepare  [X] Filter  [C] Copy logs  [G] Gamescope  [I] Paths  [Q] Quit "
            }
            ActiveTab::Environment => {
                " [↑/↓] Select  [Enter] Fix  [P] Prepare all  [R] Rescan  [F] Fork  [O] Pick exe  [K] Layer  [I] Paths  [1] Monitor  [Q] Quit "
            }
            ActiveTab::Troubleshoot => {
                " [↑/↓] Select finding  [2] Environment  [F] Fork  [S] Launch/Stop  [I] Paths  [Q] Quit "
            }
        };
        Line::from(Span::styled(text, Style::default().fg(TEXT_MAIN)))
    };
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(BG_BAR)),
        area,
    );
}

/// Trim a string to at most `max` characters (the footer is one line).
fn fit_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    text.chars().take(max).collect()
}

fn centered_rect(width_pct: u16, height: u16, area: Rect) -> Rect {
    let width = ((u32::from(area.width) * u32::from(width_pct) / 100) as u16)
        .max(48)
        .min(area.width.saturating_sub(2));
    let height = height.min(area.height.saturating_sub(2));
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    )
}

fn draw_gamescope_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(62, 13, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(PURPLE))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " GAMESCOPE // QUICK CONFIG ",
            Style::default()
                .bg(PURPLE)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let badge = |on: bool| -> Span<'static> {
        if on {
            Span::styled(
                " ON ",
                Style::default()
                    .bg(GREEN)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(" OFF ", Style::default().bg(BORDER_DIM).fg(TEXT_MUTED))
        }
    };
    let display = &app.display;
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  [Space] Backend     ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                if app.gamescope {
                    "GAMESCOPE"
                } else {
                    "WINE DIRECT"
                },
                Style::default()
                    .fg(if app.gamescope { GREEN } else { AMBER })
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("  [P]     Preset      ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                display.preset_name().to_uppercase(),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "  ({}x{} -> {}x{})",
                    display.game_w, display.game_h, display.win_w, display.win_h
                ),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled("  [A]     FSR         ", Style::default().fg(TEXT_MUTED)),
            badge(display.fsr),
        ]),
        Line::from(vec![
            Span::styled("  [F]     Fullscreen  ", Style::default().fg(TEXT_MUTED)),
            badge(display.fullscreen),
        ]),
        Line::from(vec![
            Span::styled("  [L]     FPS Cap     ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                if display.fps_limit == 0 {
                    "Unlimited".into()
                } else {
                    format!("{} fps", display.fps_limit)
                },
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  [Space/P/A/F/L] Toggle   [Esc / G] Close",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), popup);
}

fn draw_scarlett_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(76, 21, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(accent(app)))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " VICTORY // LAYER SETTINGS ",
            Style::default()
                .bg(accent(app))
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let prefs = &app.prefs;
    let row = |key: &str, label: &str, value: String, color: Color| -> Line<'static> {
        Line::from(vec![
            Span::styled(format!("  [{key:<5}] "), Style::default().fg(TEXT_MUTED)),
            Span::styled(format!("{label:<16}"), Style::default().fg(TEXT_MAIN)),
            Span::styled(
                value,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
        ])
    };
    let resolution = if prefs.series_s {
        "SERIES S (1280x720)".to_string()
    } else {
        match prefs.resolution.as_str() {
            "1080to1440" => "1080p -> 1440p".to_string(),
            "4k" => "4K (Series X)".to_string(),
            _ => "1440p native (Series X)".to_string(),
        }
    };
    let dlss = if prefs.dlss == "off" {
        "OFF".to_string()
    } else if prefs.streamline_dir.trim().is_empty() {
        format!(
            "{} (set Streamline dir with [I])",
            prefs.dlss.to_uppercase()
        )
    } else {
        prefs.dlss.to_uppercase()
    };
    let vram = if prefs.vram == "auto" {
        "AUTO".to_string()
    } else {
        format!("{} GB", prefs.vram)
    };
    let lines =
        vec![
        Line::from(""),
        row(
            "Space",
            "Console",
            if prefs.series_s {
                "SERIES S".into()
            } else {
                "SERIES X".into()
            },
            CYAN,
        ),
        row("P", "Resolution", resolution, CYAN),
        row(
            "D",
            "DLSS",
            dlss,
            if prefs.dlss == "off" {
                TEXT_MUTED
            } else {
                GREEN
            },
        ),
        row(
            "M",
            "DLSS model",
            if prefs.dlss_model.is_empty() {
                "DEFAULT".into()
            } else {
                prefs.dlss_model.to_uppercase()
            },
            CYAN,
        ),
        row(
            "F",
            "Frame gen",
            if prefs.framegen {
                "ON".into()
            } else {
                "OFF".into()
            },
            if prefs.framegen { GREEN } else { TEXT_MUTED },
        ),
        row("Y", "Frame gen type", prefs.fg_type.to_uppercase(), PURPLE),
        row(
            "G",
            "FG frames",
            if prefs.framegen {
                format!("{}x", prefs.fg_times)
            } else {
                "-".into()
            },
            PURPLE,
        ),
        row(
            "R",
            "Frame rate cap",
            if prefs.fps == 0 {
                "NONE (runtime)".into()
            } else {
                format!("{} fps", prefs.fps)
            },
            AMBER,
        ),
        row("V", "VRAM limit", vram, AMBER),
        row(
            "T",
            "Ray tracing",
            if prefs.ray_tracing {
                "ON".into()
            } else {
                "OFF".into()
            },
            if prefs.ray_tracing { GREEN } else { TEXT_MUTED },
        ),
        row(
            "O",
            "Overlay panel",
            if prefs.panel {
                "ON".into()
            } else {
                "OFF".into()
            },
            if prefs.panel { GREEN } else { TEXT_MUTED },
        ),
        row(
            "U",
            "Mouse look",
            if prefs.mouse_look {
                "ON".into()
            } else {
                "OFF".into()
            },
            BLUE,
        ),
        row(
            "I",
            "VIper mods",
            if prefs.allow_modded {
                let spec = prefs.fork.spec();
                if spec.allow_modded_opt_out {
                    format!("ON ({}=0)", spec.allow_modded_env)
                } else {
                    format!("ON ({})", spec.allow_modded_env)
                }
            } else {
                "OFF".into()
            },
            if prefs.allow_modded { GREEN } else { TEXT_MUTED },
        ),
        row("W", "Window", prefs.window_mode.to_uppercase(), BLUE),
        row(
            "N",
            "Save slot",
            if prefs.save_slot.is_empty() {
                "DEFAULT".into()
            } else {
                prefs.save_slot.to_uppercase()
            },
            BLUE,
        ),
        row(
            "A",
            "GPU (adapter)",
            if prefs.adapter.trim().is_empty() {
                "AUTO".into()
            } else {
                prefs.adapter.to_uppercase()
            },
            if prefs.adapter.trim().is_empty() {
                TEXT_MUTED
            } else {
                GREEN
            },
        ),
        Line::from(""),
        Line::from(Span::styled(
            "  [Space/P/D/M/F/Y/G/R/V/T/O/U/I/W/N/A] cycle   [L] runtime folder   [Esc / K] close",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), popup);
}

fn draw_viper_mods_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(72, 18, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(accent(app)))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " VIPER MODS // SELECT & PATCH ",
            Style::default()
                .bg(accent(app))
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(2),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    " MODS IN <GAME_DIR>/mods ",
                    Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "({} found, {} selected)",
                        app.viper_mods_available.len(),
                        app.prefs.viper_mods.len()
                    ),
                    Style::default().fg(CYAN),
                ),
            ]),
            Line::from(Span::styled(
                " Enter patches game_scarlett_master.viper with selected DLLs",
                Style::default().fg(TEXT_MUTED),
            )),
        ]),
        chunks[0],
    );
    let list_height = chunks[1].height as usize;
    let start = app
        .viper_mod_cursor
        .saturating_sub(list_height.saturating_sub(1));
    let end = (start + list_height).min(app.viper_mods_available.len());
    let mut lines = Vec::new();
    if app.viper_mods_available.is_empty() {
        lines.push(Line::from(Span::styled(
            " No .dll mods found in <game_dir>/mods/.",
            Style::default().fg(TEXT_MUTED),
        )));
    } else {
        for (idx, name) in app.viper_mods_available[start..end].iter().enumerate() {
            let real_idx = start + idx;
            let selected = real_idx == app.viper_mod_cursor;
            let enabled = app.prefs.viper_mods.iter().any(|m| m == name);
            let check = if enabled { "[x] " } else { "[ ] " };
            let marker = if selected { "▸ " } else { "  " };
            let mut line = Line::from(vec![
                Span::styled(marker, Style::default().fg(accent(app))),
                Span::styled(
                    check,
                    Style::default().fg(if enabled { GREEN } else { TEXT_MUTED }),
                ),
                Span::styled(
                    name.clone(),
                    Style::default().fg(if selected { CYAN } else { TEXT_MAIN }),
                ),
            ]);
            if selected {
                line = line.style(Style::default().bg(Color::Rgb(43, 22, 55)));
            }
            lines.push(line);
        }
    }
    f.render_widget(Paragraph::new(lines), chunks[1]);
    f.render_widget(
        Paragraph::new(vec![Line::from(Span::styled(
            " [↑/↓] Move  [Space] Toggle  [A] All  [N] None  [Enter] Patch & Apply  [Esc/V] Close",
            Style::default().fg(TEXT_MUTED),
        ))]),
        chunks[2],
    );
}

fn draw_fork_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(86, 22, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(CYAN))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " SUPPORTED FORKS (TESTED) — ONBOARDING ",
            Style::default()
                .bg(CYAN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(6),
        Constraint::Length(2),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(vec![Line::from(vec![
            Span::styled(" Active fork: ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                app.prefs.fork.label(),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   ({})", util::display_path(&app.paths.layer_exe)),
                Style::default().fg(TEXT_MUTED),
            ),
        ])]),
        chunks[0],
    );
    let mut lines: Vec<Line> = Vec::new();
    for (index, fork) in crate::config::Fork::all().iter().enumerate() {
        let spec = fork.spec();
        let selected = index == app.fork_cursor;
        let active = *fork == app.prefs.fork;
        let exe = crate::checks::detect_fork_exe(&app.prefs, *fork, app.paths.game_dir.as_deref());
        let ready = exe.is_file();
        let marker = if selected { "▌ " } else { "  " };
        let badge = if active { " [ACTIVE]" } else { "" };
        let tested = if spec.tested { " [TESTED]" } else { "" };
        let (status_label, status_color) = if ready {
            ("READY", GREEN)
        } else {
            ("MISSING", RED)
        };
        let mut head = Line::from(vec![
            Span::styled(marker, Style::default().fg(CYAN)),
            Span::styled(
                format!("{:<14}", spec.label),
                Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<8}", status_label),
                Style::default()
                    .fg(status_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                util::display_path(&exe),
                Style::default().fg(if ready { TEXT_MAIN } else { TEXT_MUTED }),
            ),
            Span::styled(tested, Style::default().fg(CYAN)),
            Span::styled(
                badge,
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
        ]);
        if selected {
            head = head.style(Style::default().bg(Color::Rgb(43, 22, 55)));
        }
        lines.push(head);
        lines.push(Line::from(vec![
            Span::raw("    "),
            Span::styled(spec.summary, Style::default().fg(TEXT_MUTED)),
        ]));
        if !ready && !spec.install_hint.is_empty() {
            lines.push(Line::from(vec![
                Span::raw("    "),
                Span::styled(
                    format!("Hint: {}", spec.install_hint),
                    Style::default().fg(Color::Yellow),
                ),
            ]));
        }
    }
    f.render_widget(Paragraph::new(lines), chunks[1]);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                " [↑/↓] Select  [Enter] Use fork  [O] Browse .exe  [R] Rescan  [Esc/F] Close",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                " Only forks tested by this suite are listed; ready forks are auto-detected.",
                Style::default().fg(CYAN),
            )),
        ]),
        chunks[2],
    );
}

fn draw_profiles_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(74, 20, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(accent(app)))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " LOADOUT // SAVED SETUPS ",
            Style::default()
                .bg(accent(app))
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(2),
    ])
    .split(inner);
    let current = if app.prefs.layer_exe.trim().is_empty() {
        "current: not set".to_string()
    } else {
        format!(
            "current: {}",
            util::display_path(Path::new(&app.prefs.layer_exe))
        )
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    " SAVED SETUPS ",
                    Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("({})", app.profiles.len()),
                    Style::default().fg(CYAN),
                ),
            ]),
            Line::from(Span::styled(
                format!(" {current}"),
                Style::default().fg(TEXT_MUTED),
            )),
        ]),
        chunks[0],
    );
    let list_height = chunks[1].height as usize;
    let start = app
        .profile_cursor
        .saturating_sub(list_height.saturating_sub(1));
    let end = (start + list_height).min(app.profiles.len());
    let mut lines = Vec::new();
    if app.profiles.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No saved setups yet. Press [N] to save the current one.",
            Style::default().fg(TEXT_MUTED),
        )));
    } else {
        for (offset, profile) in app.profiles[start..end].iter().enumerate() {
            let index = start + offset;
            let selected = index == app.profile_cursor;
            let marker = if selected { "▌ " } else { "  " };
            let style = if selected {
                Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT_MAIN)
            };
            let layer = if profile.layer_exe.is_empty() {
                "no layer".to_string()
            } else {
                util::display_path(Path::new(&profile.layer_exe))
            };
            let detail = if profile.game_dir.trim().is_empty() {
                layer
            } else {
                format!(
                    "{layer}  ·  game: {}",
                    util::display_path(Path::new(profile.game_dir.trim()))
                )
            };
            let mut line = Line::from(vec![
                Span::styled(marker, Style::default().fg(accent(app))),
                Span::styled(format!("{:<20}", profile.name), style),
                Span::styled(detail, Style::default().fg(TEXT_MUTED)),
            ]);
            if selected {
                line = line.style(Style::default().bg(Color::Rgb(43, 22, 55)));
            }
            lines.push(line);
        }
    }
    f.render_widget(Paragraph::new(lines), chunks[1]);
    let footer: Vec<Line> = if app.profile_naming {
        vec![Line::from(vec![
            Span::styled(" Name: ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                format!("{}_", app.profile_input),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   [Enter] save  [Esc] cancel",
                Style::default().fg(TEXT_MUTED),
            ),
        ])]
    } else {
        vec![
            Line::from(Span::styled(
                " [↑/↓] Select  [Enter] Apply  [N] New  [Del] Delete  [X] Open folder  [Esc/B] Close",
                Style::default().fg(TEXT_MUTED),
            )),
            Line::from(Span::styled(
                " Set path on the selected setup:  [G] Game  [L] Layer  [F] Folder  [W] Wine  [P] Prefix  [S] Streamline",
                Style::default().fg(CYAN),
            )),
        ]
    };
    f.render_widget(Paragraph::new(footer), chunks[2]);
}

fn draw_settings_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(76, 14, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(CYAN))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " PATHS & RUNTIME ",
            Style::default()
                .bg(CYAN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let mut lines = vec![
        Line::from(Span::styled(
            fit_text(
                SettingsForm::hint(app.settings_field),
                popup.width.saturating_sub(2) as usize,
            ),
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(""),
    ];
    for index in 0..SettingsForm::FIELDS {
        let value = match index {
            0 => &app.settings.layer_exe,
            1 => &app.settings.game_dir,
            2 => &app.settings.wine,
            3 => &app.settings.prefix,
            _ => &app.settings.streamline_dir,
        };
        let selected = index == app.settings_field;
        let prefix = if selected { "▌ " } else { "  " };
        let style = if selected {
            Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT_MAIN)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::default().fg(CYAN)),
            Span::styled(
                format!("{:<16}", SettingsForm::label(index)),
                Style::default().fg(TEXT_MUTED),
            ),
            Span::styled(
                format!("{}{}", value, if selected { "_" } else { "" }),
                style,
            ),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        fit_text(
            " [Tab/↑↓] Field  [Backspace] Edit  [Ctrl+U] Clear  [F2] Browse  [Enter] Save  [Esc] Cancel",
            popup.width.saturating_sub(2) as usize,
        ),
        Style::default().fg(TEXT_MUTED),
    )));
    f.render_widget(Paragraph::new(lines).block(block), popup);
}

fn draw_browser_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(76, 20, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(CYAN))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            format!(
                " SELECT {} ",
                app.browser_target.label_for(app.prefs.fork).to_uppercase()
            ),
            Style::default()
                .bg(CYAN)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(1),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    " DIR ",
                    Style::default()
                        .bg(BLUE)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {}", util::display_path(&app.browser.cwd)),
                    Style::default().fg(TEXT_MAIN),
                ),
            ]),
            Line::from(Span::styled(
                " ─────────────────────────────────────────────────────────────",
                Style::default().fg(BORDER_DIM),
            )),
        ]),
        chunks[0],
    );
    let list_height = chunks[1].height as usize;
    let total = app.browser.entries.len();
    let start = app
        .browser
        .cursor
        .saturating_sub(list_height.saturating_sub(1));
    let end = (start + list_height).min(total);
    let mut lines = Vec::new();
    if total == 0 {
        lines.push(Line::from(Span::styled(
            "  (no folders or .exe files here)",
            Style::default().fg(TEXT_MUTED),
        )));
    } else {
        for (offset, entry) in app.browser.entries[start..end].iter().enumerate() {
            let index = start + offset;
            let selected = index == app.browser.cursor;
            let (tag, color) = if entry.is_dir {
                ("[DIR] ", BLUE)
            } else {
                ("[EXE] ", GREEN)
            };
            let prefix = if selected { "▌ " } else { "  " };
            let style = if selected {
                Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT_MUTED)
            };
            let mut spans = vec![
                Span::styled(prefix, Style::default().fg(CYAN)),
                Span::styled(tag, Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Span::styled(entry.name.clone(), style),
            ];
            if entry.name.eq_ignore_ascii_case("ScarlettPort-Runtime.exe") {
                spans.push(Span::styled(
                    "  ★ LAYER",
                    Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
                ));
            }
            lines.push(Line::from(spans));
        }
    }
    f.render_widget(Paragraph::new(lines), chunks[1]);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " [↑/↓] Nav  [Enter] Open/Select  [Space] Use this folder  [D] Downloads  [H] Home  [.] CWD  [Esc] Cancel",
            Style::default().fg(TEXT_MUTED),
        ))),
        chunks[2],
    );
}

fn draw_help_modal(f: &mut Frame, area: Rect) {
    let popup = centered_rect(78, 30, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(PINK))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " VICTORY LINUX SUITE // KEYBINDINGS ",
            Style::default()
                .bg(PINK)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let lines = vec![
        Line::from(Span::styled(
            " NAVIGATION",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        key_line("1 / 2 / 3", "Monitor · Environment · Troubleshoot"),
        key_line("Tab", "Cycle tabs"),
        Line::from(""),
        Line::from(Span::styled(
            " SESSION",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        key_line("S", "Launch active fork, or stop the supervised session"),
        key_line("Ctrl+K", "Panic button: terminate the game process group"),
        key_line("X", "Cycle the log filter on Monitor"),
        key_line("↑/↓ · PgUp/PgDn", "Scroll the log stream"),
        key_line("Home / End", "Jump to the oldest / newest line"),
        key_line("C", "Copy every log line to the clipboard"),
        Line::from(""),
        Line::from(Span::styled(
            " ENVIRONMENT",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        key_line("↑ / ↓", "Select a dependency check"),
        key_line(
            "Enter",
            "Run the selected automatic fix or open its terminal",
        ),
        key_line("P", "Prepare everything that can be automated"),
        key_line("R", "Rescan the environment"),
        key_line("K", "Layer settings (console, resolution, DLSS, fps…)"),
        key_line("F", "Select active fork (Darner / ScarlettPort / Larp)"),
        key_line("B", "Loadout (save / load full presets)"),
        key_line("T", "Theme & logo FX (palette, animation, speed)"),
        key_line(
            "O / I / G",
            "Pick fork .exe / paths (game, Wine, prefix) / gamescope",
        ),
        Line::from(""),
        Line::from(Span::styled(
            " GENERAL",
            Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
        )),
        key_line("L / D", "Open the log folder / the runtime folder"),
        key_line("Ctrl+P", "Hold to reveal redacted log paths"),
        key_line("?", "This help"),
        key_line("Q / Ctrl+C", "Quit"),
        Line::from(""),
        Line::from(Span::styled(
            " Local agents post progress to agent-progress.json; it shows in the notice",
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(Span::styled(
            " line and in the AGENT SESSION panel (tab 3). Only allowlisted codes render.",
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(Span::styled(
            " Drag with the mouse to select text; [C] copies the whole log stream.",
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(Span::styled(
            " Paths in logs are redacted by default; Ctrl+P reveals the current line.",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), popup);
}

fn draw_theme_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(56, 12, area);
    f.render_widget(Clear, popup);
    let accent = accent(app);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(accent))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " THEME & LOGO FX ",
            Style::default()
                .bg(accent)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let swatches: Vec<Span> = app
        .palette
        .colors()
        .into_iter()
        .map(|c| Span::styled("██", Style::default().fg(c)))
        .collect();
    let mut palette_line = vec![
        Span::styled("  [P] Palette    ", Style::default().fg(TEXT_MUTED)),
        Span::styled(
            format!("{}  ", app.palette.label()),
            Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
        ),
    ];
    palette_line.extend(swatches);
    let lines = vec![
        Line::from(""),
        Line::from(palette_line),
        Line::from(vec![
            Span::styled("  [A] Animation  ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                app.anim_mode.label(),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("  [V] Speed      ", Style::default().fg(TEXT_MUTED)),
            Span::styled(
                speed_label(app.anim_speed),
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  [P] Palette  [A] Animation  [V] Speed  [Esc/T] Close",
            Style::default().fg(TEXT_MUTED),
        )),
        Line::from(Span::styled(
            "  Saved to config.json; the banner logo animates live.",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), popup);
}

fn key_line(key: &str, description: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("  {key:<14}"),
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        ),
        Span::styled(description.to_string(), Style::default().fg(TEXT_MAIN)),
    ])
}

fn draw_error_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let popup = centered_rect(68, 12, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(RED))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " TROUBLESHOOTING GUARD // ERROR DETECTED ",
            Style::default()
                .bg(RED)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ));
    let (title, hint) = match &app.active_advisory {
        Some(finding) => (finding.title.clone(), finding.hint.clone()),
        None => (
            "Error detected in session".into(),
            "Open the Monitor log and the Troubleshoot tab.".into(),
        ),
    };
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  PROBLEM:  ",
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                title,
                Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  FIX:      ",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(hint, Style::default().fg(TEXT_MAIN)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  [Enter / Esc] Dismiss    [D] Disable error popups",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        popup,
    );
}

fn draw_panic_modal(f: &mut Frame, area: Rect, app: &AppState) {
    let width = area.width.clamp(36, 62);
    let height = area.height.clamp(7, 11);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(RED).add_modifier(Modifier::BOLD))
        .style(Style::default().bg(BG_PANEL))
        .title(Span::styled(
            " ⚠ PANIC BUTTON TRIGGERED ",
            Style::default()
                .bg(RED)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    let state = if app.running {
        "Terminating the ScarlettPort process group…"
    } else {
        "The session is already stopped."
    };
    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "  PANIC BUTTON (Ctrl+K)",
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {state}"),
            Style::default().fg(TEXT_MAIN).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "  Press [Enter] or [Esc] to close",
            Style::default().fg(TEXT_MUTED),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_threshold_leaves_room_for_the_environment_table() {
        assert!(compact(Rect::new(0, 0, 71, 30)));
        assert!(compact(Rect::new(0, 0, 72, 29)));
        assert!(!compact(Rect::new(0, 0, 72, 30)));
    }

    #[test]
    fn wrapped_text_stays_within_the_requested_width() {
        for line in wrap_text("a short sentence that has to wrap across several lines", 18) {
            assert!(line.len() <= 18);
        }
    }

    #[test]
    fn footer_text_is_trimmed_to_the_available_width() {
        let long = "RAM + page file is below 52 GiB — press [2] for the swapfile fix.";
        assert_eq!(fit_text(long, 200), long);
        assert_eq!(fit_text(long, 10).chars().count(), 10);
        assert_eq!(fit_text("", 5), "");
    }

    #[test]
    fn settings_form_derives_the_runtime_directory() {
        let mut prefs = Prefs::default();
        let form = SettingsForm {
            layer_exe: "/games/scarlett/ScarlettPort-Runtime.exe".into(),
            game_dir: "/games/title".into(),
            wine: "/usr/bin/wine".into(),
            prefix: "/home/example/.wine".into(),
            streamline_dir: "/games/streamline".into(),
        };
        form.apply(&mut prefs);
        assert_eq!(prefs.runtime_dir, "/games/scarlett");
        assert_eq!(prefs.game_dir, "/games/title");
        assert_eq!(prefs.streamline_dir, "/games/streamline");
        assert_eq!(prefs.wine, "/usr/bin/wine");
    }

    #[test]
    fn settings_hints_cover_every_field_and_name_the_real_browse_key() {
        for index in 0..SettingsForm::FIELDS {
            let hint = SettingsForm::hint(index);
            assert!(
                hint.contains("[F2]"),
                "field {index} must name the browse key"
            );
            assert!(
                !hint.contains("[O]"),
                "field {index} still points at the old key"
            );
        }
        assert!(SettingsForm::hint(1).contains("game_scarlett_master.exe"));
    }
}
