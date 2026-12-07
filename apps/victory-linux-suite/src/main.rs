mod checks;
mod clipboard;
mod config;
mod guard;
mod host;
mod metrics;
mod ops;
mod private_files;
mod runner;
mod suite;
mod theme;
mod ui;
mod util;

use checks::{Check, Fix, ScarlettPaths, Status};
use clap::Parser;
use config::Prefs;
use crossterm::event::{
    self, DisableFocusChange, EnableFocusChange, Event, KeyCode, KeyEventKind, KeyModifiers,
    KeyboardEnhancementFlags, ModifierKeyCode, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::ExecutableCommand;
use host::{probe_host_info, sample_host_metrics, HostInfo, HostMetrics};
use metrics::RunStats;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use runner::{spawn_scarlett, try_attach_scarlett, LaunchOptions, RunnerEvent, Session};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};
use ui::{
    ActiveTab, AppState, BrowserOwner, BrowserState, BrowserTarget, LogFilter, ModalKind,
    SettingsForm,
};

#[derive(Parser, Debug)]
#[command(
    name = "victory-linux-suite",
    version,
    about = "Linux TUI for VIctory (Darner & ScarlettPort): prepare, configure, launch, monitor, and troubleshoot under Wine/Proton"
)]
struct Cli {
    /// Folder holding the compatibility layer (`darner.exe` or `ScarlettPort-Runtime.exe`).
    #[arg(long, env = "VICTORY_LINUX_SUITE_DIR")]
    runtime_dir: Option<String>,
    /// The layer to run (`darner.exe`, `ScarlettPort-Runtime.exe`, or `ScarlettPort.exe`).
    #[arg(long, alias = "scarlett-exe", env = "VICTORY_LINUX_SUITE_EXE")]
    layer_exe: Option<String>,
    /// The title's `.exe` or the folder that contains it.
    #[arg(long, env = "VICTORY_LINUX_SUITE_GAME")]
    game: Option<String>,
    /// Wine/Proton executable (default: newest GE-Proton, then system wine).
    #[arg(long, env = "VICTORY_LINUX_SUITE_WINE")]
    wine: Option<String>,
    /// WINEPREFIX to use.
    #[arg(long, env = "WINEPREFIX")]
    prefix: Option<String>,
    /// NVIDIA Streamline SDK folder (holds `sl.interposer.dll`); enables DLSS.
    #[arg(long, env = "VICTORY_STREAMLINE_DIR")]
    streamline_dir: Option<String>,
    /// Series X profile (Series S, the lighter one, is the default).
    #[arg(long)]
    series_x: bool,
    /// Output profile: `1440` (default), `1080to1440` or `4k`.
    #[arg(long)]
    res: Option<String>,
    /// DLSS mode: `off`, `dlaa`, `quality`, `balanced`, `performance` or `ultraperformance`.
    #[arg(long)]
    dlss: Option<String>,
    /// DLSS model (`SCARLETT_DLSS_PRESET`): `auto`, `k`, `j`, `m` or `l`.
    #[arg(long)]
    dlss_model: Option<String>,
    /// Frame generation (needs a kind that has its files: DLSS or FSR).
    #[arg(long)]
    framegen: bool,
    /// Frame generation kind: `auto`, `dlss`, `fsr` or `fsr4`.
    #[arg(long)]
    fg_type: Option<String>,
    /// Frames shown per rendered frame while frame generation is on (2-6).
    #[arg(long)]
    fg_times: Option<u32>,
    /// Frame-rate cap in fps (0 = the runtime's own pacing).
    #[arg(long)]
    fps: Option<u32>,
    /// VRAM budget: `auto` or a size in GB.
    #[arg(long)]
    vram: Option<String>,
    /// The title's own ray-traced indirect light.
    #[arg(long)]
    ray_tracing: bool,
    /// Show the fps/stats overlay panel (`SCARLETT_PANEL`).
    #[arg(long)]
    panel: bool,
    /// Turn mouse look off.
    #[arg(long)]
    no_mouse_look: bool,
    /// Allow VIper mods (`SCARLETT_ALLOW_MODDED=1`) and prefer `game_scarlett_master.viper`.
    #[arg(long)]
    allow_modded: bool,
    /// Window mode: `borderless` (default) or `windowed`.
    #[arg(long)]
    display: Option<String>,
    /// The save slot name (`SCARLETT_SAVE_SLOT`).
    #[arg(long)]
    save_slot: Option<String>,
    /// The card to run on (`SCARLETT_ADAPTER`): its index or a piece of its name.
    #[arg(long)]
    adapter: Option<String>,
    /// Log verbosity: `full` or `warn`.
    #[arg(long)]
    log: Option<String>,
    /// Extra SCARLETT_* switch (NAME=VALUE); repeatable.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    set: Vec<String>,
    /// Extra environment variable for the runtime (NAME=VALUE); repeatable. Use for
    /// `VK_ICD_FILENAMES` on hybrid laptops or the `VKD3D_*` workarounds.
    #[arg(long = "env", value_name = "NAME=VALUE")]
    env: Vec<String>,
    /// Wrap the layer in Gamescope.
    #[arg(long)]
    gamescope: bool,
    /// Do not prepare dependencies automatically before a launch.
    #[arg(long)]
    no_auto_prepare: bool,
    /// Print the dependency audit and exit.
    #[arg(long)]
    check: bool,
    /// Install every missing runtime that can be automated, then exit.
    #[arg(long)]
    prepare: bool,
    /// Launch ScarlettPort without the TUI and stream its log to stdout.
    #[arg(long)]
    run: bool,
    /// Maximum seconds for --run (0 = until the session exits).
    #[arg(long, default_value_t = 0)]
    duration: u64,
    /// Apply a saved setup from the loadout, by name.
    #[arg(long)]
    setup: Option<String>,
    /// List saved setups and exit.
    #[arg(long = "list-setups")]
    list_setups: bool,
    /// List supported forks tested with this suite and their disk status, then exit.
    #[arg(long)]
    forks: bool,
    /// Save the current options as a setup with this name, then exit.
    #[arg(long = "save-setup", value_name = "NAME")]
    save_setup: Option<String>,
    /// Print what a configuration reset would remove, then exit. Only the
    /// suite's own configuration is touched; Wine prefixes, runtimes, games,
    /// logs and saves are never deleted.
    #[arg(long)]
    reset_config: bool,
    /// With --reset-config: actually delete instead of printing a dry run.
    #[arg(long)]
    yes: bool,
    /// Scan a folder for private data that would ship in the source archive
    /// (credentials, local config, logs, test screenshots, binaries), then
    /// exit. Nothing is deleted.
    #[arg(long, value_name = "DIR", num_args = 0..=1, default_missing_value = ".")]
    preflight: Option<String>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    if cli.reset_config {
        return ops::reset_command(cli.yes);
    }
    if let Some(dir) = cli.preflight.as_deref() {
        return ops::preflight_command(Path::new(dir));
    }
    let has_saved_prefs = config::has_saved_prefs();
    let mut prefs = config::load_prefs();
    if !has_saved_prefs && cli.setup.is_none() && cli.layer_exe.is_none() {
        checks::auto_select_detected_fork(&mut prefs);
    }
    if let Some(name) = cli.setup.as_ref() {
        match config::list_profiles()
            .into_iter()
            .find(|profile| profile.name == *name)
        {
            Some(profile) => profile.apply(&mut prefs),
            None => return Err(format!("no saved setup named {name}").into()),
        }
    }
    apply_cli(&cli, &mut prefs)?;
    if cli.forks {
        let game_dir = checks::resolve_paths(&prefs).game_dir;
        for fork in config::Fork::all() {
            let spec = fork.spec();
            let exe = checks::detect_fork_exe(&prefs, fork, game_dir.as_deref());
            let status = if exe.is_file() { "READY" } else { "MISSING" };
            let active = if fork == prefs.fork { " [ACTIVE]" } else { "" };
            let tested = if spec.tested { " [TESTED]" } else { "" };
            println!(
                "{:<14} {:<8}{}{}\n  exe:  {}\n  info: {}\n  hint: {}",
                spec.label,
                status,
                tested,
                active,
                exe.display(),
                spec.summary,
                spec.install_hint,
            );
        }
        return Ok(());
    }
    if cli.list_setups {
        for profile in config::list_profiles() {
            println!("{:<20} {}", profile.name, profile.layer_exe);
        }
        return Ok(());
    }
    if let Some(name) = cli.save_setup.as_ref() {
        let Some(name) = config::sanitize_profile_name(name) else {
            return Err("invalid profile name".into());
        };
        config::save_profile(&config::Profile::from_prefs(&name, &prefs))?;
        println!("Saved setup {name}");
        return Ok(());
    }

    let host_info = probe_host_info();
    let host_metrics = sample_host_metrics(host_info.has_nvidia_smi);
    let paths = checks::resolve_paths(&prefs);
    let checks = checks::run_checks(&paths, &prefs, &host_info, &host_metrics, prefs.gamescope);

    if cli.check {
        print_checks(&checks);
        let failures = checks::required_failures(&checks);
        if !failures.is_empty() {
            eprintln!("\n{} required dependency failure(s).", failures.len());
            return Err("environment is not ready".into());
        }
        return Ok(());
    }
    if cli.prepare {
        return prepare_headless(&paths, &prefs, &host_info, &host_metrics, prefs.gamescope);
    }
    if cli.run {
        return run_headless(&prefs, &paths, &host_info, &host_metrics, cli.duration);
    }

    let findings = guard::build_findings(
        &checks,
        &host_info,
        &host_metrics,
        &[],
        &RunStats::default(),
        false,
        prefs.gamescope,
    );
    let summary = checks::summary(&checks);
    let mut app = AppState {
        prefs: prefs.clone(),
        paths: paths.clone(),
        check_cursor: checks
            .iter()
            .position(|check| check.status.needs_attention())
            .unwrap_or(0),
        checks,
        findings,
        finding_cursor: 0,
        tab: if summary.required_fail > 0 {
            ActiveTab::Environment
        } else {
            ActiveTab::Monitor
        },
        modal: if !has_saved_prefs || !paths.layer_exe.is_file() {
            ModalKind::Fork
        } else {
            ModalKind::None
        },
        browser: BrowserState::default(),
        settings: SettingsForm::from_prefs(&prefs, &paths),
        settings_field: 0,
        host_info,
        host_metrics,
        stats: RunStats::default(),
        running: false,
        status_text: "Idle".into(),
        agent_activity: None,
        notice: String::new(),
        elapsed_secs: 0,
        logs: Vec::new(),
        log_filter: LogFilter::All,
        log_scroll: 0,
        env_busy: false,
        env_progress: String::new(),
        show_error_popups: prefs.show_error_popups,
        advisory_shown_this_run: false,
        active_advisory: None,
        gamescope: prefs.gamescope,
        display: prefs.display.clone(),
        config_summary: checks::config_summary(&prefs, &paths),
        anim_tick: 0,
        palette: prefs.palette,
        anim_mode: prefs.anim_mode,
        anim_speed: prefs.anim_speed,
        profiles: config::list_profiles(),
        profile_cursor: 0,
        fork_cursor: config::Fork::all()
            .iter()
            .position(|f| *f == prefs.fork)
            .unwrap_or(0),
        profile_input: String::new(),
        profile_naming: false,
        browser_target: BrowserTarget::LayerExe,
        browser_owner: BrowserOwner::Prefs,
        viper_mods_available: Vec::new(),
        viper_mod_cursor: 0,
    };

    // Warn once at start when RAM + page file is below what the title commits (it
    // crashes at Frame 0 with an NVIDIA NV_ERR_NO_MEMORY when the host runs out).
    if app
        .checks
        .iter()
        .any(|check| check.id == "swap" && check.status == Status::Warn)
    {
        app.notice = "RAM + page file is below 52 GiB — press [2] for the swapfile fix.".into();
    }

    let interrupted = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        signal_hook::flag::register(signal, Arc::clone(&interrupted))?;
    }

    enable_raw_mode()?;
    let mut restore = TerminalRestore {
        keyboard_enhanced: false,
    };
    io::stdout().execute(EnterAlternateScreen)?;
    io::stdout().execute(EnableFocusChange)?;
    if crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false) {
        io::stdout().execute(PushKeyboardEnhancementFlags(
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES,
        ))?;
        restore.keyboard_enhanced = true;
    }
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    run_event_loop(
        &mut terminal,
        &mut app,
        &interrupted,
        restore.keyboard_enhanced,
    )
}

/// Apply CLI overrides onto the stored preferences, validating the enumerated
/// values the layer accepts.
fn apply_cli(cli: &Cli, prefs: &mut Prefs) -> Result<(), String> {
    if let Some(value) = cli.runtime_dir.as_ref() {
        prefs.runtime_dir = value.clone();
        if cli.layer_exe.is_none() {
            prefs.layer_exe.clear();
        }
    }
    if let Some(value) = cli.layer_exe.as_ref() {
        let p = util::expand_path(value);
        let fork = config::Fork::from_exe_path(&p).unwrap_or(prefs.fork);
        prefs.set_fork_exe(fork, value.clone());
    }
    if let Some(value) = cli.game.as_ref() {
        prefs.game_dir = value.clone();
    }
    if let Some(value) = cli.wine.as_ref() {
        prefs.wine = value.clone();
    }
    if let Some(value) = cli.prefix.as_ref() {
        prefs.prefix = value.clone();
    }
    if let Some(value) = cli.streamline_dir.as_ref() {
        prefs.streamline_dir = value.clone();
    }
    if cli.series_x {
        prefs.series_s = false;
    }
    if let Some(value) = cli.res.as_ref() {
        if !["1440", "1080to1440", "4k"].contains(&value.as_str()) {
            return Err("--res must be 1440, 1080to1440 or 4k".into());
        }
        prefs.resolution = value.clone();
    }
    if let Some(value) = cli.dlss.as_ref() {
        if !crate::suite::DLSS_MODES.contains(&value.as_str()) {
            return Err(
                "--dlss must be off, dlaa, quality, balanced, performance or ultraperformance"
                    .into(),
            );
        }
        prefs.dlss = value.clone();
    }
    if let Some(value) = cli.dlss_model.as_ref() {
        if !["", "auto", "k", "j", "m", "l"].contains(&value.as_str()) {
            return Err("--dlss-model must be auto, k, j, m or l".into());
        }
        prefs.dlss_model = value.clone();
    }
    if cli.framegen {
        prefs.framegen = true;
    }
    if let Some(value) = cli.fg_type.as_ref() {
        if !crate::suite::FG_TYPES.contains(&value.as_str()) {
            return Err("--fg-type must be auto, dlss, fsr or fsr4".into());
        }
        prefs.fg_type = value.clone();
    }
    if let Some(value) = cli.fg_times {
        prefs.fg_times = value.clamp(2, 6);
    }
    if let Some(value) = cli.fps {
        prefs.fps = value;
    }
    if let Some(value) = cli.vram.as_ref() {
        if value != "auto" && value.parse::<u64>().map(|gb| gb == 0).unwrap_or(true) {
            return Err("--vram must be auto or a positive integer".into());
        }
        prefs.vram = value.clone();
    }
    if cli.ray_tracing {
        prefs.ray_tracing = true;
    }
    if cli.panel {
        prefs.panel = true;
    }
    if cli.no_mouse_look {
        prefs.mouse_look = false;
    }
    if cli.allow_modded {
        prefs.allow_modded = true;
    }
    if let Some(value) = cli.display.as_ref() {
        if !["borderless", "windowed"].contains(&value.as_str()) {
            return Err("--display must be borderless or windowed".into());
        }
        prefs.window_mode = value.clone();
    }
    if let Some(value) = cli.save_slot.as_ref() {
        prefs.save_slot = value.clone();
    }
    if let Some(value) = cli.adapter.as_ref() {
        prefs.adapter = value.clone();
    }
    if let Some(value) = cli.log.as_ref() {
        if !["full", "warn"].contains(&value.as_str()) {
            return Err("--log must be full or warn".into());
        }
        prefs.log_level = value.clone();
    }
    for raw in &cli.set {
        if !raw.contains('=') {
            return Err(format!("--set expects NAME=VALUE, got: {raw}"));
        }
    }
    prefs.extra_settings.extend(cli.set.iter().cloned());
    for raw in &cli.env {
        if !raw.contains('=') {
            return Err(format!("--env expects NAME=VALUE, got: {raw}"));
        }
    }
    prefs.extra_env.extend(cli.env.iter().cloned());
    if cli.gamescope {
        prefs.gamescope = true;
    }
    if cli.no_auto_prepare {
        prefs.auto_prepare = false;
    }
    Ok(())
}

struct TerminalRestore {
    keyboard_enhanced: bool,
}

impl Drop for TerminalRestore {
    fn drop(&mut self) {
        if self.keyboard_enhanced {
            let _ = io::stdout().execute(PopKeyboardEnhancementFlags);
        }
        let _ = io::stdout().execute(DisableFocusChange);
        let _ = disable_raw_mode();
        let _ = io::stdout().execute(LeaveAlternateScreen);
        let _ = io::stdout().execute(crossterm::cursor::Show);
    }
}

fn print_checks(checks: &[Check]) {
    let mut group = None;
    for check in checks {
        if group != Some(check.group) {
            println!("\n{}", check.group.label());
            group = Some(check.group);
        }
        println!(
            "  {:<4} {:<24} {}",
            check.status.label(),
            check.title,
            check.detail
        );
        if check.status.needs_attention() && !check.hint.is_empty() {
            println!("       hint: {}", check.hint);
        }
        if let Some(fix) = &check.fix {
            if check.status.needs_attention() {
                println!("       fix:  {}", fix.label());
            }
        }
    }
}

fn prepare_headless(
    paths: &ScarlettPaths,
    prefs: &Prefs,
    host_info: &HostInfo,
    host_metrics: &HostMetrics,
    gamescope: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("victory-linux-suite // environment preparation");
    let (_log, checks) = checks::prepare_all(
        paths,
        prefs,
        host_info,
        host_metrics,
        gamescope,
        &mut |message| println!("  {message}"),
    );
    println!("\nFinal dependency audit:");
    print_checks(&checks);
    if checks::required_failures(&checks).is_empty() {
        Ok(())
    } else {
        Err("environment still has required failures".into())
    }
}

fn run_headless(
    prefs: &Prefs,
    paths: &ScarlettPaths,
    host_info: &HostInfo,
    host_metrics: &HostMetrics,
    duration: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut checks = checks::run_checks(paths, prefs, host_info, host_metrics, prefs.gamescope);
    if !checks::required_failures(&checks).is_empty() && prefs.auto_prepare {
        println!("Preparing missing dependencies before launch…");
        let (_log, prepared) = checks::prepare_all(
            paths,
            prefs,
            host_info,
            host_metrics,
            prefs.gamescope,
            &mut |message| println!("  {message}"),
        );
        checks = prepared;
    }
    let failures = checks::required_failures(&checks);
    if !failures.is_empty() {
        for check in failures {
            eprintln!("{}: {}", check.title, check.detail);
        }
        return Err("environment is not ready; run --prepare".into());
    }

    let (tx, rx) = mpsc::sync_channel(1024);
    let mut child = spawn_scarlett(
        LaunchOptions {
            paths,
            prefs,
            gamescope: prefs.gamescope,
            display: &prefs.display,
        },
        tx,
    )?;
    println!(
        "ScarlettPort running with {} ({})",
        paths.wine_label,
        if prefs.gamescope {
            "gamescope"
        } else {
            "wine direct"
        }
    );
    let started = Instant::now();
    let mut stats = RunStats::default();
    let limit = (duration > 0).then(|| Duration::from_secs(duration));
    loop {
        for RunnerEvent::Line(line) in rx.try_iter() {
            stats.record(&line);
            println!("{line}");
        }
        if let Some(limit) = limit {
            if started.elapsed() >= limit {
                break;
            }
        }
        if let Some(status) = child.try_wait()? {
            let deadline = Instant::now() + Duration::from_millis(300);
            while let Ok(RunnerEvent::Line(line)) =
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                stats.record(&line);
                println!("{line}");
            }
            println!(
                "\nSession exited: {status} after {:.1}s; WARN={} ERR={}",
                started.elapsed().as_secs_f64(),
                stats.warnings,
                stats.errors
            );
            let findings = guard::build_findings(
                &checks,
                host_info,
                host_metrics,
                &[],
                &stats,
                false,
                prefs.gamescope,
            );
            if !findings.is_empty() {
                println!("Troubleshooting guard:");
                for finding in findings {
                    println!(
                        "  [{}] {}: {}",
                        finding.severity.label(),
                        finding.title,
                        finding.hint
                    );
                }
            }
            return if status.success() {
                Ok(())
            } else {
                Err(format!("session failed ({status})").into())
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.stop()?;
    println!("\nStopped after {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

enum EnvEvent {
    Log(String),
    Finished {
        log: Vec<String>,
        checks: Vec<Check>,
        then_launch: bool,
    },
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    interrupted: &AtomicBool,
    can_preview: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let (open_tx, open_rx) = mpsc::channel();
    let (env_tx, env_rx) = mpsc::channel::<EnvEvent>();
    let mut child: Option<Session> = None;
    let mut output: Option<mpsc::Receiver<RunnerEvent>> = None;
    let mut started_at: Option<Instant> = None;
    let mut finished_duration: Option<Duration> = None;
    let mut preview_until: Option<Instant> = None;
    let mut last_scan = Instant::now();
    let mut last_agent_poll = Instant::now();
    let mut last_attach_poll = Instant::now() - Duration::from_secs(2);
    let nvidia = app.host_info.has_nvidia_smi;
    let (metrics_tx, metrics_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        while metrics_tx.send(sample_host_metrics(nvidia)).is_ok() {
            std::thread::sleep(Duration::from_secs(2));
        }
    });

    while !interrupted.load(Ordering::Relaxed) {
        for message in open_rx.try_iter() {
            app.notice = message;
        }

        if let Some(session) = child.as_mut() {
            if let Some(status) = session.try_wait()? {
                child = None;
                finished_duration = started_at.map(|start| start.elapsed());
                app.elapsed_secs = finished_duration.map_or(0, |duration| duration.as_secs());
                app.running = false;
                app.status_text = if status.success() {
                    "Finished"
                } else {
                    app.notice = format!("Session failed ({status})");
                    "Failed"
                }
                .into();
                refresh_findings(app);
            }
        } else if !app.running
            && !app.env_busy
            && last_attach_poll.elapsed() >= Duration::from_secs(1)
        {
            last_attach_poll = Instant::now();
            try_attach_session(
                app,
                &mut child,
                &mut output,
                &mut started_at,
                &mut finished_duration,
            );
        }

        let mut got_lines = false;
        let mut new_lines = 0usize;
        if let Some(receiver) = &output {
            for RunnerEvent::Line(line) in mpsc::Receiver::try_iter(receiver).take(1024) {
                got_lines = true;
                if app.show_error_popups && !app.advisory_shown_this_run {
                    if let Some(finding) = guard::classify_error_line(&line) {
                        app.active_advisory = Some(finding);
                        app.advisory_shown_this_run = true;
                        app.modal = ModalKind::ErrorAdvisory;
                    }
                }
                let parsed = app.stats.record_for_monitor(line, can_preview);
                app.logs.push(parsed);
                new_lines += 1;
                if app.logs.len() > 600 {
                    app.logs.remove(0);
                }
            }
        }
        if got_lines {
            // Keep a scrolled-up viewport anchored on the same lines as the tail grows.
            if app.log_scroll > 0 {
                app.log_scroll = app
                    .log_scroll
                    .saturating_add(new_lines)
                    .min(app.logs.len().saturating_sub(1));
            }
            refresh_findings(app);
        }

        if let Ok(metrics) = metrics_rx.try_recv() {
            app.host_metrics = metrics;
        }

        // Local agent handoff: read one allowlisted status from the runtime directory.
        if last_agent_poll.elapsed() >= Duration::from_millis(500) {
            app.agent_activity = ops::read_agent_progress();
            last_agent_poll = Instant::now();
        }

        while let Ok(event) = env_rx.try_recv() {
            match event {
                EnvEvent::Log(message) => {
                    app.env_progress = message.clone();
                    app.notice = message;
                }
                EnvEvent::Finished {
                    log,
                    checks,
                    then_launch,
                } => {
                    app.env_busy = false;
                    app.checks = checks;
                    refresh_context(app);
                    app.env_progress.clear();
                    if let Some(last) = log.last() {
                        app.notice = last.clone();
                    }
                    if then_launch {
                        if checks::required_failures(&app.checks).is_empty() {
                            start_session(
                                app,
                                &mut child,
                                &mut output,
                                &mut started_at,
                                &mut finished_duration,
                            );
                        } else {
                            app.tab = ActiveTab::Environment;
                            app.notice = "Environment still has required failures; see [2].".into();
                        }
                    }
                }
            }
        }

        if app.running {
            if let Some(start) = started_at {
                app.elapsed_secs = start.elapsed().as_secs();
            }
        }
        if last_scan.elapsed() >= Duration::from_secs(5) && !app.env_busy {
            refresh_context(app);
            last_scan = Instant::now();
        }
        app.anim_tick = app.anim_tick.wrapping_add(1);

        let show_paths = preview_until.is_some_and(|until| Instant::now() < until);
        let frame_area = terminal
            .draw(|frame| ui::draw(frame, app, can_preview, show_paths))?
            .area;

        if event::poll(Duration::from_millis(80))? {
            match event::read()? {
                Event::FocusLost | Event::Resize(_, _) => preview_until = None,
                Event::Key(key) => {
                    if let Some(reveal) = preview_key(key) {
                        preview_until = (reveal
                            && can_preview
                            && app.tab == ActiveTab::Monitor
                            && app.modal == ModalKind::None
                            && !ui::compact(frame_area))
                        .then(|| Instant::now() + Duration::from_secs(2));
                        continue;
                    }
                    preview_until = None;
                    if key.kind != KeyEventKind::Press {
                        continue;
                    }
                    if key.modifiers == KeyModifiers::CONTROL
                        && matches!(key.code, KeyCode::Char('k' | 'K'))
                    {
                        if app.running {
                            app.modal = ModalKind::PanicButton;
                            app.status_text = "PANIC BUTTON TRIGGERED".into();
                            app.notice = "PANIC BUTTON (Ctrl+K) — terminating the session…".into();
                            let _ = terminal.draw(|frame| ui::draw(frame, app, false, false));
                            if let Some(mut session) = child.take() {
                                session.stop()?;
                            }
                            finished_duration = started_at.map(|start| start.elapsed());
                            app.elapsed_secs =
                                finished_duration.map_or(0, |duration| duration.as_secs());
                            app.running = false;
                            app.notice = "PANIC BUTTON (Ctrl+K) — session terminated.".into();
                        } else {
                            app.notice = "PANIC BUTTON (Ctrl+K): no active session.".into();
                        }
                        continue;
                    }
                    if is_quit(key, app.modal) {
                        if let Some(mut session) = child.take() {
                            session.stop()?;
                        }
                        break;
                    }
                    if app.running
                        && matches!(key.code, KeyCode::Char('s' | 'S'))
                        && !key.modifiers.intersects(
                            KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                        )
                    {
                        if let Some(mut session) = child.take() {
                            session.stop()?;
                        }
                        finished_duration = started_at.map(|start| start.elapsed());
                        app.elapsed_secs =
                            finished_duration.map_or(0, |duration| duration.as_secs());
                        app.running = false;
                        app.status_text = "Stopped".into();
                        refresh_findings(app);
                        continue;
                    }
                    if ui::compact(frame_area)
                        && !matches!(key.code, KeyCode::Esc | KeyCode::Char('s' | 'S'))
                    {
                        continue;
                    }
                    if key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                        && !(key.modifiers == KeyModifiers::CONTROL
                            && matches!(key.code, KeyCode::Char('u' | 'U')))
                    {
                        continue;
                    }
                    // The launch key is only wired into the base screen. Panels that
                    // do not use it would otherwise swallow [S] silently.
                    if !app.running
                        && matches!(key.code, KeyCode::Char('s' | 'S'))
                        && matches!(
                            app.modal,
                            ModalKind::Browser
                                | ModalKind::Gamescope
                                | ModalKind::ScarlettPort
                                | ModalKind::Help
                                | ModalKind::ErrorAdvisory
                                | ModalKind::PanicButton
                                | ModalKind::ThemeFX
                        )
                    {
                        app.notice = "Close this panel ([Esc]) to launch with [S].".into();
                        continue;
                    }

                    match app.modal {
                        ModalKind::PanicButton => {
                            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                                app.modal = ModalKind::None;
                            }
                            continue;
                        }
                        ModalKind::ThemeFX => {
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('t' | 'T') => {
                                    app.modal = ModalKind::None;
                                    let _ = config::save_prefs(&app.prefs);
                                }
                                KeyCode::Char('p' | 'P') => {
                                    app.palette = app.palette.next();
                                    app.prefs.palette = app.palette;
                                    let _ = config::save_prefs(&app.prefs);
                                }
                                KeyCode::Char('a' | 'A') => {
                                    app.anim_mode = app.anim_mode.next();
                                    app.prefs.anim_mode = app.anim_mode;
                                    let _ = config::save_prefs(&app.prefs);
                                }
                                KeyCode::Char('v' | 'V') => {
                                    app.anim_speed = (app.anim_speed + 1) % 3;
                                    app.prefs.anim_speed = app.anim_speed;
                                    let _ = config::save_prefs(&app.prefs);
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::ErrorAdvisory => {
                            match key.code {
                                KeyCode::Esc | KeyCode::Enter => app.modal = ModalKind::None,
                                KeyCode::Char('d' | 'D') => {
                                    app.show_error_popups = false;
                                    app.modal = ModalKind::None;
                                    app.notice =
                                        "Error popups disabled; re-enable them in [I].".into();
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::Help => {
                            if matches!(
                                key.code,
                                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?' | 'h' | 'H')
                            ) {
                                app.modal = ModalKind::None;
                            }
                            continue;
                        }
                        ModalKind::Fork => {
                            let forks = config::Fork::all();
                            let fork_count = forks.len();
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('f' | 'F') => {
                                    app.modal = ModalKind::None;
                                }
                                KeyCode::Up => {
                                    app.fork_cursor = app.fork_cursor.saturating_sub(1);
                                }
                                KeyCode::Down => {
                                    if fork_count > 0 {
                                        app.fork_cursor = (app.fork_cursor + 1).min(fork_count - 1);
                                    }
                                }
                                KeyCode::Enter if !app.running => {
                                    if let Some(&fork) = forks.get(app.fork_cursor) {
                                        app.prefs.fork = fork;
                                        if let Err(error) = config::save_prefs(&app.prefs) {
                                            app.notice = error;
                                        } else {
                                            app.notice = format!("Active fork: {}", fork.label());
                                        }
                                        refresh_context(app);
                                        app.modal = ModalKind::None;
                                    }
                                }
                                KeyCode::Char('r' | 'R') if !app.running => {
                                    checks::auto_select_detected_fork(&mut app.prefs);
                                    refresh_context(app);
                                    app.fork_cursor = config::Fork::all()
                                        .iter()
                                        .position(|f| *f == app.prefs.fork)
                                        .unwrap_or(0);
                                    app.notice = "Rescanned tested forks on disk.".into();
                                }
                                KeyCode::Char('o' | 'O') if !app.running => {
                                    if let Some(&fork) = forks.get(app.fork_cursor) {
                                        app.prefs.fork = fork;
                                        refresh_context(app);
                                        open_browser_for(
                                            app,
                                            BrowserTarget::LayerExe,
                                            BrowserOwner::Prefs,
                                        );
                                        app.modal = ModalKind::Browser;
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::Gamescope => {
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('g' | 'G') => {
                                    app.modal = ModalKind::None;
                                    app.prefs.gamescope = app.gamescope;
                                    app.prefs.display = app.display.clone();
                                    let _ = config::save_prefs(&app.prefs);
                                    refresh_context(app);
                                }
                                KeyCode::Char(' ') | KeyCode::Enter if !app.running => {
                                    app.gamescope = !app.gamescope;
                                }
                                KeyCode::Char('p' | 'P') if !app.running => {
                                    app.display.cycle_preset();
                                }
                                KeyCode::Char('a' | 'A') if !app.running => {
                                    app.display.fsr = !app.display.fsr;
                                }
                                KeyCode::Char('f' | 'F') if !app.running => {
                                    app.display.fullscreen = !app.display.fullscreen;
                                }
                                KeyCode::Char('l' | 'L') if !app.running => {
                                    app.display.cycle_fps();
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::ScarlettPort => {
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('k' | 'K') => {
                                    app.modal = ModalKind::None;
                                    let _ = config::save_prefs(&app.prefs);
                                    refresh_context(app);
                                }
                                KeyCode::Char(' ') if !app.running => {
                                    app.prefs.series_s = !app.prefs.series_s;
                                }
                                KeyCode::Char('p' | 'P') if !app.running => {
                                    app.prefs.resolution = cycle_str(
                                        &app.prefs.resolution,
                                        &["1440", "1080to1440", "4k"],
                                    );
                                }
                                KeyCode::Char('d' | 'D') if !app.running => {
                                    app.prefs.dlss = cycle_str(
                                        &app.prefs.dlss,
                                        &[
                                            "off",
                                            "dlaa",
                                            "quality",
                                            "balanced",
                                            "performance",
                                            "ultraperformance",
                                        ],
                                    );
                                }
                                KeyCode::Char('m' | 'M') if !app.running => {
                                    app.prefs.dlss_model = cycle_str(
                                        &app.prefs.dlss_model,
                                        &["", "auto", "k", "j", "m", "l"],
                                    );
                                }
                                KeyCode::Char('f' | 'F') if !app.running => {
                                    app.prefs.framegen = !app.prefs.framegen;
                                }
                                KeyCode::Char('y' | 'Y') if !app.running => {
                                    app.prefs.fg_type = cycle_str(
                                        &app.prefs.fg_type,
                                        &["auto", "dlss", "fsr", "fsr4"],
                                    );
                                }
                                KeyCode::Char('g' | 'G') if !app.running => {
                                    app.prefs.fg_times = if app.prefs.fg_times >= 6 {
                                        2
                                    } else {
                                        app.prefs.fg_times + 1
                                    };
                                }
                                KeyCode::Char('r' | 'R') if !app.running => {
                                    app.prefs.fps = cycle_u32(app.prefs.fps, &[0, 30, 60, 120]);
                                }
                                KeyCode::Char('v' | 'V') if !app.running => {
                                    app.prefs.vram = cycle_str(
                                        &app.prefs.vram,
                                        &["auto", "6", "8", "12", "16", "24"],
                                    );
                                }
                                KeyCode::Char('t' | 'T') if !app.running => {
                                    app.prefs.ray_tracing = !app.prefs.ray_tracing;
                                }
                                KeyCode::Char('o' | 'O') if !app.running => {
                                    app.prefs.panel = !app.prefs.panel;
                                }
                                KeyCode::Char('u' | 'U') if !app.running => {
                                    app.prefs.mouse_look = !app.prefs.mouse_look;
                                }
                                KeyCode::Char('i' | 'I') if !app.running => {
                                    app.prefs.allow_modded = !app.prefs.allow_modded;
                                }
                                KeyCode::Char('w' | 'W') if !app.running => {
                                    app.prefs.window_mode = cycle_str(
                                        &app.prefs.window_mode,
                                        &["borderless", "windowed"],
                                    );
                                }
                                KeyCode::Char('n' | 'N') if !app.running => {
                                    app.prefs.save_slot = cycle_str(
                                        &app.prefs.save_slot,
                                        &["", "slot1", "slot2", "slot3", "slot4"],
                                    );
                                }
                                KeyCode::Char('a' | 'A') if !app.running => {
                                    app.prefs.adapter = cycle_str(
                                        &app.prefs.adapter,
                                        &["", "NVIDIA", "AMD", "Intel"],
                                    );
                                }
                                KeyCode::Char('l' | 'L') if !app.running => {
                                    app.settings = SettingsForm::from_prefs(&app.prefs, &app.paths);
                                    open_browser_for(
                                        app,
                                        BrowserTarget::ScarlettPortDir,
                                        BrowserOwner::Prefs,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::ViperMods => match key.code {
                            KeyCode::Esc | KeyCode::Char('v' | 'V') => {
                                app.modal = ModalKind::None;
                            }
                            KeyCode::Up => {
                                app.viper_mod_cursor = app.viper_mod_cursor.saturating_sub(1);
                            }
                            KeyCode::Down => {
                                if !app.viper_mods_available.is_empty() {
                                    app.viper_mod_cursor = (app.viper_mod_cursor + 1)
                                        .min(app.viper_mods_available.len() - 1);
                                }
                            }
                            KeyCode::Char(' ') => {
                                if let Some(name) =
                                    app.viper_mods_available.get(app.viper_mod_cursor).cloned()
                                {
                                    if let Some(pos) =
                                        app.prefs.viper_mods.iter().position(|m| m == &name)
                                    {
                                        app.prefs.viper_mods.remove(pos);
                                    } else {
                                        app.prefs.viper_mods.push(name);
                                    }
                                    let _ = config::save_prefs(&app.prefs);
                                }
                            }
                            KeyCode::Char('a' | 'A') => {
                                app.prefs.viper_mods = app.viper_mods_available.clone();
                                let _ = config::save_prefs(&app.prefs);
                            }
                            KeyCode::Char('n' | 'N') => {
                                app.prefs.viper_mods.clear();
                                let _ = config::save_prefs(&app.prefs);
                            }
                            KeyCode::Enter => {
                                app.prefs.allow_modded = !app.prefs.viper_mods.is_empty();
                                let _ = config::save_prefs(&app.prefs);
                                app.notice = patch_viper_with_mods(app);
                                refresh_context(app);
                                app.modal = ModalKind::None;
                            }
                            _ => {}
                        },
                        ModalKind::Profiles => {
                            if app.profile_naming {
                                match key.code {
                                    KeyCode::Esc => {
                                        app.profile_naming = false;
                                        app.profile_input.clear();
                                    }
                                    KeyCode::Backspace => {
                                        app.profile_input.pop();
                                    }
                                    KeyCode::Enter => {
                                        if let Some(name) =
                                            config::sanitize_profile_name(&app.profile_input)
                                        {
                                            let profile =
                                                config::Profile::from_prefs(&name, &app.prefs);
                                            match config::save_profile(&profile) {
                                                Ok(()) => {
                                                    app.notice = format!("Saved setup {name}");
                                                    app.profiles = config::list_profiles();
                                                    app.profile_naming = false;
                                                    app.profile_input.clear();
                                                }
                                                Err(error) => app.notice = error,
                                            }
                                        } else {
                                            app.notice =
                                                "Name must start with a letter or digit.".into();
                                        }
                                    }
                                    KeyCode::Char(c)
                                        if !c.is_control() && app.profile_input.len() < 40 =>
                                    {
                                        app.profile_input.push(c);
                                    }
                                    _ => {}
                                }
                                continue;
                            }
                            match key.code {
                                KeyCode::Esc | KeyCode::Char('b' | 'B') => {
                                    app.modal = ModalKind::None
                                }
                                KeyCode::Up => {
                                    app.profile_cursor = app.profile_cursor.saturating_sub(1)
                                }
                                KeyCode::Down => {
                                    if !app.profiles.is_empty() {
                                        app.profile_cursor =
                                            (app.profile_cursor + 1).min(app.profiles.len() - 1);
                                    }
                                }
                                KeyCode::Char('n' | 'N') => {
                                    app.profile_naming = true;
                                    app.profile_input = suggested_profile_name(app);
                                }
                                KeyCode::Delete => {
                                    if let Some(profile) =
                                        app.profiles.get(app.profile_cursor).cloned()
                                    {
                                        match config::delete_profile(&profile.name) {
                                            Ok(()) => {
                                                app.notice = format!("Deleted {}", profile.name);
                                                app.profiles = config::list_profiles();
                                                app.profile_cursor = app
                                                    .profile_cursor
                                                    .min(app.profiles.len().saturating_sub(1));
                                            }
                                            Err(error) => app.notice = error,
                                        }
                                    }
                                }
                                KeyCode::Char('x' | 'X') => {
                                    if let Some(profile) =
                                        app.profiles.get(app.profile_cursor).cloned()
                                    {
                                        let target = if !profile.runtime_dir.is_empty() {
                                            profile.runtime_dir
                                        } else {
                                            profile.layer_exe
                                        };
                                        app.notice =
                                            match open_folder_in_fm(&target, open_tx.clone()) {
                                                Ok(()) => "Opening the setup's folder…".into(),
                                                Err(error) => error,
                                            };
                                    }
                                }
                                KeyCode::Char('g' | 'G') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::GameDir,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Char('l' | 'L') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::LayerExe,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Char('f' | 'F') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::ScarlettPortDir,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Char('w' | 'W') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::Wine,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Char('p' | 'P') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::Prefix,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Char('s' | 'S') => {
                                    open_browser_for(
                                        app,
                                        BrowserTarget::StreamlineDir,
                                        BrowserOwner::Profile,
                                    );
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Enter => {
                                    if let Some(profile) =
                                        app.profiles.get(app.profile_cursor).cloned()
                                    {
                                        profile.apply(&mut app.prefs);
                                        match config::save_prefs(&app.prefs) {
                                            Ok(()) => {
                                                app.notice =
                                                    format!("Applied setup {}", profile.name);
                                                refresh_context(app);
                                                app.modal = ModalKind::None;
                                            }
                                            Err(error) => app.notice = error,
                                        }
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::Settings => {
                            match key.code {
                                KeyCode::Esc => app.modal = ModalKind::None,
                                KeyCode::Tab | KeyCode::Down => {
                                    app.settings_field =
                                        (app.settings_field + 1) % SettingsForm::FIELDS
                                }
                                KeyCode::Up => {
                                    app.settings_field = (app.settings_field + SettingsForm::FIELDS
                                        - 1)
                                        % SettingsForm::FIELDS
                                }
                                KeyCode::Backspace => {
                                    app.settings.field_mut(app.settings_field).pop();
                                }
                                KeyCode::Char('u' | 'U')
                                    if key.modifiers == KeyModifiers::CONTROL =>
                                {
                                    app.settings.field_mut(app.settings_field).clear();
                                }
                                KeyCode::F(2) => {
                                    let target = match app.settings_field {
                                        0 => BrowserTarget::LayerExe,
                                        1 => BrowserTarget::GameDir,
                                        2 => BrowserTarget::Wine,
                                        3 => BrowserTarget::Prefix,
                                        _ => BrowserTarget::StreamlineDir,
                                    };
                                    open_browser_for(app, target, BrowserOwner::Prefs);
                                    app.modal = ModalKind::Browser;
                                }
                                KeyCode::Enter => {
                                    app.settings.apply(&mut app.prefs);
                                    app.prefs.gamescope = app.gamescope;
                                    app.prefs.display = app.display.clone();
                                    match config::save_prefs(&app.prefs) {
                                        Ok(()) => {
                                            app.notice =
                                                "Paths saved; rescanning environment.".into();
                                            refresh_context(app);
                                            app.modal = ModalKind::None;
                                        }
                                        Err(error) => app.notice = error,
                                    }
                                }
                                KeyCode::Char(character)
                                    if !character.is_control()
                                        && !key.modifiers.intersects(
                                            KeyModifiers::CONTROL
                                                | KeyModifiers::ALT
                                                | KeyModifiers::SUPER,
                                        ) =>
                                {
                                    let field = app.settings.field_mut(app.settings_field);
                                    if field.len() < 512 {
                                        field.push(character);
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::Browser => {
                            match key.code {
                                KeyCode::Esc => app.modal = ModalKind::None,
                                KeyCode::Up => {
                                    app.browser.cursor = app.browser.cursor.saturating_sub(1)
                                }
                                KeyCode::Down => {
                                    if !app.browser.entries.is_empty() {
                                        app.browser.cursor = (app.browser.cursor + 1)
                                            .min(app.browser.entries.len() - 1);
                                    }
                                }
                                KeyCode::Backspace => {
                                    if let Some(parent) =
                                        app.browser.cwd.parent().map(Path::to_path_buf)
                                    {
                                        app.browser.load_dir(parent);
                                    }
                                }
                                KeyCode::Char('h' | 'H') => {
                                    if let Ok(home) = std::env::var("HOME") {
                                        app.browser.load_dir(home.into());
                                    }
                                }
                                KeyCode::Char('d' | 'D') => {
                                    if let Ok(home) = std::env::var("HOME") {
                                        let downloads = Path::new(&home).join("Downloads");
                                        if downloads.is_dir() {
                                            app.browser.load_dir(downloads);
                                        }
                                    }
                                }
                                KeyCode::Char('.') => {
                                    if let Ok(cwd) = std::env::current_dir() {
                                        app.browser.load_dir(cwd);
                                    }
                                }
                                KeyCode::Enter => {
                                    if let Some(entry) =
                                        app.browser.entries.get(app.browser.cursor).cloned()
                                    {
                                        if entry.is_dir {
                                            app.browser.load_dir(entry.path);
                                        } else {
                                            apply_browser_pick(app, entry.path, false);
                                        }
                                    }
                                }
                                KeyCode::Char(' ') => {
                                    let cwd = app.browser.cwd.clone();
                                    apply_browser_pick(app, cwd, true);
                                }
                                _ => {}
                            }
                            continue;
                        }
                        ModalKind::None => {}
                    }

                    match key.code {
                        KeyCode::Tab => {
                            app.tab = match app.tab {
                                ActiveTab::Monitor => ActiveTab::Environment,
                                ActiveTab::Environment => ActiveTab::Troubleshoot,
                                ActiveTab::Troubleshoot => ActiveTab::Monitor,
                            }
                        }
                        KeyCode::Char('1') => app.tab = ActiveTab::Monitor,
                        KeyCode::Char('2') => app.tab = ActiveTab::Environment,
                        KeyCode::Char('3') => app.tab = ActiveTab::Troubleshoot,
                        KeyCode::Char('?') => app.modal = ModalKind::Help,
                        KeyCode::Char('i') | KeyCode::Char('I') => {
                            app.settings = SettingsForm::from_prefs(&app.prefs, &app.paths);
                            app.settings_field = 0;
                            app.modal = ModalKind::Settings;
                        }
                        KeyCode::Char('k') | KeyCode::Char('K') => {
                            app.modal = ModalKind::ScarlettPort
                        }
                        KeyCode::Char('m' | 'M') if !app.running => {
                            app.prefs.allow_modded = !app.prefs.allow_modded;
                            let _ = config::save_prefs(&app.prefs);
                            refresh_context(app);
                            app.notice = format!(
                                "VIper mods {} ({})",
                                if app.prefs.allow_modded { "ON" } else { "OFF" },
                                app.paths
                                    .game_exe
                                    .as_deref()
                                    .and_then(|p| p.file_name())
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("no game")
                            );
                        }
                        KeyCode::Char('b') | KeyCode::Char('B') => {
                            app.profiles = config::list_profiles();
                            app.profile_cursor = 0;
                            app.profile_naming = false;
                            app.modal = ModalKind::Profiles;
                        }
                        KeyCode::Char('v') | KeyCode::Char('V') if !app.running => {
                            if let Some(game_dir) = app.paths.game_dir.as_deref() {
                                app.viper_mods_available = config::discover_viper_mods(game_dir);
                            } else {
                                app.viper_mods_available.clear();
                            }
                            app.viper_mod_cursor = 0;
                            app.modal = ModalKind::ViperMods;
                        }
                        KeyCode::Char('g') | KeyCode::Char('G') => app.modal = ModalKind::Gamescope,
                        KeyCode::Char('t') | KeyCode::Char('T') => app.modal = ModalKind::ThemeFX,
                        KeyCode::Char('o') | KeyCode::Char('O') => {
                            app.settings = SettingsForm::from_prefs(&app.prefs, &app.paths);
                            app.settings_field = 0;
                            open_browser_for(app, BrowserTarget::LayerExe, BrowserOwner::Prefs);
                            app.modal = ModalKind::Browser;
                        }
                        KeyCode::Char('s') | KeyCode::Char('S') => {
                            if app.running {
                                if let Some(mut session) = child.take() {
                                    session.stop()?;
                                }
                                finished_duration = started_at.map(|start| start.elapsed());
                                app.elapsed_secs =
                                    finished_duration.map_or(0, |duration| duration.as_secs());
                                app.running = false;
                                app.status_text = "Stopped".into();
                                refresh_findings(app);
                            } else {
                                let needs_prepare = start_session(
                                    app,
                                    &mut child,
                                    &mut output,
                                    &mut started_at,
                                    &mut finished_duration,
                                );
                                if needs_prepare {
                                    begin_prepare(app, env_tx.clone(), true);
                                }
                            }
                        }
                        KeyCode::Char('p') | KeyCode::Char('P') => {
                            if !app.env_busy {
                                begin_prepare(app, env_tx.clone(), false);
                            }
                        }
                        KeyCode::Char('r') | KeyCode::Char('R') => {
                            refresh_context(app);
                            app.notice = "Environment rescanned.".into();
                        }
                        KeyCode::Char('f') | KeyCode::Char('F') => {
                            app.fork_cursor = config::Fork::all()
                                .iter()
                                .position(|f| *f == app.prefs.fork)
                                .unwrap_or(0);
                            app.modal = ModalKind::Fork;
                        }
                        KeyCode::Char('x') | KeyCode::Char('X')
                            if app.tab == ActiveTab::Monitor =>
                        {
                            app.log_filter = app.log_filter.next();
                            app.log_scroll = 0;
                        }
                        KeyCode::Up if app.tab == ActiveTab::Monitor => {
                            scroll_logs(app, 4);
                        }
                        KeyCode::Down if app.tab == ActiveTab::Monitor => {
                            scroll_logs(app, -4);
                        }
                        KeyCode::PageUp if app.tab == ActiveTab::Monitor => {
                            scroll_logs(app, 20);
                        }
                        KeyCode::PageDown if app.tab == ActiveTab::Monitor => {
                            scroll_logs(app, -20);
                        }
                        KeyCode::Home if app.tab == ActiveTab::Monitor => {
                            app.log_scroll = app.logs.len().saturating_sub(1);
                        }
                        KeyCode::End if app.tab == ActiveTab::Monitor => {
                            app.log_scroll = 0;
                        }
                        KeyCode::Up if app.tab == ActiveTab::Environment => {
                            app.check_cursor = app.check_cursor.saturating_sub(1);
                        }
                        KeyCode::Down if app.tab == ActiveTab::Environment => {
                            if !app.checks.is_empty() {
                                app.check_cursor = (app.check_cursor + 1).min(app.checks.len() - 1);
                            }
                        }
                        KeyCode::Enter if app.tab == ActiveTab::Environment => {
                            run_selected_fix(app, env_tx.clone());
                        }
                        KeyCode::Up if app.tab == ActiveTab::Troubleshoot => {
                            app.finding_cursor = app.finding_cursor.saturating_sub(1);
                        }
                        KeyCode::Down if app.tab == ActiveTab::Troubleshoot => {
                            if !app.findings.is_empty() {
                                app.finding_cursor =
                                    (app.finding_cursor + 1).min(app.findings.len() - 1);
                            }
                        }
                        KeyCode::Enter if app.tab == ActiveTab::Troubleshoot => {
                            if let Some(finding) = app.active_finding() {
                                if let Some(id) = finding.check_id {
                                    if let Some(index) =
                                        app.checks.iter().position(|check| check.id == id)
                                    {
                                        app.check_cursor = index;
                                        app.tab = ActiveTab::Environment;
                                    }
                                }
                            }
                        }
                        KeyCode::Char('c') | KeyCode::Char('C') => {
                            copy_logs(app, open_tx.clone());
                        }
                        KeyCode::Char('l') | KeyCode::Char('L') => {
                            let target = app.paths.logs_dir.clone();
                            app.notice =
                                match open_folder_in_fm(&target.to_string_lossy(), open_tx.clone())
                                {
                                    Ok(()) => "Opening the layer's log folder…".into(),
                                    Err(error) => error,
                                };
                        }
                        KeyCode::Char('d') | KeyCode::Char('D') => {
                            let target = app.paths.runtime_dir.clone();
                            app.notice =
                                match open_folder_in_fm(&target.to_string_lossy(), open_tx.clone())
                                {
                                    Ok(()) => "Opening the ScarlettPort folder…".into(),
                                    Err(error) => error,
                                };
                        }
                        KeyCode::Esc if app.tab != ActiveTab::Monitor => {
                            app.tab = ActiveTab::Monitor;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn patch_viper_with_mods(app: &AppState) -> String {
    let Some(game_dir) = app.paths.game_dir.as_deref() else {
        return "Set game folder first.".into();
    };
    if app.prefs.viper_mods.is_empty() {
        return "VIper mods OFF (0 mods selected).".into();
    }
    let exe_in = game_dir.join("game_scarlett_master.exe");
    let exe_out = game_dir.join("game_scarlett_master.viper");
    let patcher = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".local/bin/viper-patch"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("viper-patch"));
    let mut cmd = std::process::Command::new(patcher);
    cmd.arg(&exe_in).arg("-o").arg(&exe_out);
    for dll in &app.prefs.viper_mods {
        cmd.arg("--mod").arg(game_dir.join("mods").join(dll));
    }
    match cmd.output() {
        Ok(out) if out.status.success() => format!(
            "Patched game_scarlett_master.viper ({} mod(s))",
            app.prefs.viper_mods.len()
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            format!("viper-patch failed: {}", err.trim())
        }
        Err(e) => format!("viper-patch error: {e}"),
    }
}

fn cycle_str(current: &str, options: &[&str]) -> String {
    let index = options
        .iter()
        .position(|option| *option == current)
        .unwrap_or(0);
    options[(index + 1) % options.len()].to_string()
}

fn cycle_u32(current: u32, options: &[u32]) -> u32 {
    let index = options
        .iter()
        .position(|option| *option == current)
        .unwrap_or(0);
    options[(index + 1) % options.len()]
}

fn suggested_profile_name(app: &AppState) -> String {
    let base = if !app.prefs.layer_exe.trim().is_empty() {
        Path::new(&app.prefs.layer_exe)
            .parent()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
    } else {
        None
    };
    base.filter(|name| !name.is_empty())
        .unwrap_or_else(|| "scarlett".into())
}

/// Point the browser at `target`, starting in the folder the current value lives
/// in (or in the folder itself when the target is a directory).
fn open_browser_for(app: &mut AppState, target: BrowserTarget, owner: BrowserOwner) {
    app.browser_target = target;
    app.browser_owner = owner;
    let profile_field = |profile: &config::Profile, target: BrowserTarget| match target {
        BrowserTarget::LayerExe => profile.layer_exe.clone(),
        BrowserTarget::GameDir => profile.game_dir.clone(),
        BrowserTarget::ScarlettPortDir => profile.runtime_dir.clone(),
        BrowserTarget::Wine => profile.wine.clone(),
        BrowserTarget::Prefix => profile.prefix.clone(),
        BrowserTarget::StreamlineDir => profile.streamline_dir.clone(),
    };
    let value = match owner {
        BrowserOwner::Prefs => match target {
            BrowserTarget::LayerExe => {
                let active = app.prefs.active_exe_pref().trim();
                if !active.is_empty() {
                    active.to_string()
                } else if app.paths.fork == app.prefs.fork && app.paths.layer_exe.exists() {
                    app.paths.layer_exe.to_string_lossy().into_owned()
                } else if !app.prefs.game_dir.trim().is_empty() {
                    app.prefs.game_dir.clone()
                } else if let Some(game_dir) = &app.paths.game_dir {
                    game_dir.to_string_lossy().into_owned()
                } else {
                    String::new()
                }
            }
            BrowserTarget::GameDir => app.settings.game_dir.clone(),
            BrowserTarget::ScarlettPortDir => app.prefs.runtime_dir.clone(),
            BrowserTarget::Wine => app.settings.wine.clone(),
            BrowserTarget::Prefix => app.settings.prefix.clone(),
            BrowserTarget::StreamlineDir => app.settings.streamline_dir.clone(),
        },
        BrowserOwner::Profile => app
            .profiles
            .get(app.profile_cursor)
            .map(|profile| profile_field(profile, target))
            .unwrap_or_default(),
    };
    let path = Path::new(&value);
    if path.is_dir() {
        app.browser.load_dir(path.to_path_buf());
    } else {
        app.browser.open(&value);
    }
}

/// Store a Browser pick in the live prefs or the selected saved setup.
fn apply_browser_pick(app: &mut AppState, path: std::path::PathBuf, is_dir: bool) {
    let path_str = path.to_string_lossy().into_owned();
    let parent = || {
        path.parent()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let runtime_beside = |dir: &Path| {
        for name in ["ScarlettPort-Runtime.exe", "scarlett.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
        let nested = dir.join("runtime/ScarlettPort-Runtime.exe");
        nested
            .is_file()
            .then(|| nested.to_string_lossy().into_owned())
    };

    match app.browser_owner {
        BrowserOwner::Prefs => {
            match app.browser_target {
                BrowserTarget::LayerExe => {
                    if is_dir {
                        let spec = app.prefs.fork.spec();
                        let found_in_dir = if spec.runtime_dir_from_exe {
                            spec.exe_names
                                .iter()
                                .map(|n| path.join(n))
                                .find(|p| p.is_file())
                        } else {
                            None
                        };
                        if let Some(exe) = found_in_dir {
                            app.prefs
                                .set_fork_exe(app.prefs.fork, exe.to_string_lossy().into_owned());
                        } else {
                            app.prefs.runtime_dir = path_str;
                            if let Some(layer) = runtime_beside(&path) {
                                app.prefs.layer_exe = layer;
                            }
                        }
                    } else {
                        let fork = config::Fork::from_exe_path(&path).unwrap_or(app.prefs.fork);
                        app.prefs.set_fork_exe(fork, path_str);
                    }
                }
                BrowserTarget::GameDir => app.prefs.game_dir = path_str,
                BrowserTarget::ScarlettPortDir => {
                    app.prefs.runtime_dir = path_str;
                    if let Some(layer) = runtime_beside(&path) {
                        app.prefs.layer_exe = layer;
                    }
                }
                BrowserTarget::Wine => app.prefs.wine = path_str,
                BrowserTarget::Prefix => app.prefs.prefix = path_str,
                BrowserTarget::StreamlineDir => app.prefs.streamline_dir = path_str,
            }
            match config::save_prefs(&app.prefs) {
                Ok(()) => {
                    app.notice = format!(
                        "Set {} to {}",
                        app.browser_target.label_for(app.prefs.fork),
                        util::display_path(&path)
                    );
                    refresh_context(app);
                    app.modal = ModalKind::None;
                }
                Err(error) => app.notice = error,
            }
        }
        BrowserOwner::Profile => {
            let Some(profile) = app.profiles.get_mut(app.profile_cursor) else {
                app.modal = ModalKind::Profiles;
                return;
            };
            match app.browser_target {
                BrowserTarget::LayerExe => {
                    if is_dir {
                        profile.runtime_dir = path_str;
                        if let Some(layer) = runtime_beside(&path) {
                            profile.layer_exe = layer;
                        }
                    } else {
                        profile.layer_exe = path_str;
                        profile.runtime_dir = parent();
                    }
                }
                BrowserTarget::GameDir => profile.game_dir = path_str,
                BrowserTarget::ScarlettPortDir => {
                    profile.runtime_dir = path_str;
                    if let Some(layer) = runtime_beside(&path) {
                        profile.layer_exe = layer;
                    }
                }
                BrowserTarget::Wine => profile.wine = path_str,
                BrowserTarget::Prefix => profile.prefix = path_str,
                BrowserTarget::StreamlineDir => profile.streamline_dir = path_str,
            }
            let updated = profile.clone();
            match config::save_profile(&updated) {
                Ok(()) => {
                    updated.apply(&mut app.prefs);
                    let _ = config::save_prefs(&app.prefs);
                    app.notice = format!(
                        "Updated setup {} ({})",
                        updated.name,
                        app.browser_target.label()
                    );
                    app.profiles = config::list_profiles();
                    refresh_context(app);
                    app.modal = ModalKind::Profiles;
                }
                Err(error) => app.notice = error,
            }
        }
    }
}

fn refresh_context(app: &mut AppState) {
    app.paths = checks::resolve_paths(&app.prefs);
    app.checks = checks::run_checks(
        &app.paths,
        &app.prefs,
        &app.host_info,
        &app.host_metrics,
        app.gamescope,
    );
    app.config_summary = checks::config_summary(&app.prefs, &app.paths);
    if app.modal != ModalKind::Settings {
        app.settings = SettingsForm::from_prefs(&app.prefs, &app.paths);
    }
    if app.checks.is_empty() {
        app.check_cursor = 0;
    } else {
        app.check_cursor = app.check_cursor.min(app.checks.len() - 1);
    }
    refresh_findings(app);
}

fn refresh_findings(app: &mut AppState) {
    app.findings = guard::build_findings(
        &app.checks,
        &app.host_info,
        &app.host_metrics,
        &app.logs,
        &app.stats,
        app.running,
        app.gamescope,
    );
    if app.findings.is_empty() {
        app.finding_cursor = 0;
    } else {
        app.finding_cursor = app.finding_cursor.min(app.findings.len() - 1);
    }
}

/// Scroll the Monitor log stream by `delta` lines. Positive moves towards older
/// lines (further from the live tail), negative returns towards the tail.
fn scroll_logs(app: &mut AppState, delta: i64) {
    let max = app.logs.len().saturating_sub(1);
    let next = if delta >= 0 {
        app.log_scroll.saturating_add(delta as usize)
    } else {
        app.log_scroll.saturating_sub(delta.unsigned_abs() as usize)
    };
    app.log_scroll = next.min(max);
}

/// Copy every buffered log line to the system clipboard off the UI thread.
fn copy_logs(app: &AppState, results: mpsc::Sender<String>) {
    if app.logs.is_empty() {
        let _ = results.send("No log lines to copy yet.".into());
        return;
    }
    let mut text = String::new();
    for line in &app.logs {
        text.push_str(line.preview().unwrap_or(&line.text));
        text.push('\n');
    }
    let count = app.logs.len();
    std::thread::spawn(move || {
        let message = match clipboard::copy(&text) {
            Ok(()) => format!("Copied {count} log line(s) to the clipboard."),
            Err(error) => format!("Clipboard copy failed: {error}"),
        };
        let _ = results.send(message);
    });
}

fn begin_prepare(app: &mut AppState, sender: mpsc::Sender<EnvEvent>, then_launch: bool) {
    if app.running {
        app.notice = "Stop the session before changing the environment.".into();
        return;
    }
    if app.env_busy {
        app.notice = "Environment preparation is already running.".into();
        return;
    }
    if app.paths.wine.is_empty() {
        app.tab = ActiveTab::Environment;
        app.notice =
            "Install Wine or GE-Proton first; [Enter] on the runtime check opens a terminal."
                .into();
        return;
    }
    app.env_busy = true;
    app.tab = ActiveTab::Environment;
    app.env_progress = "Starting dependency preparation…".into();
    let paths = app.paths.clone();
    let prefs = app.prefs.clone();
    let host_info = app.host_info.clone();
    let host_metrics = app.host_metrics.clone();
    let gamescope = app.gamescope;
    std::thread::spawn(move || {
        let (log, checks) = checks::prepare_all(
            &paths,
            &prefs,
            &host_info,
            &host_metrics,
            gamescope,
            &mut |message| {
                let _ = sender.send(EnvEvent::Log(message));
            },
        );
        let _ = sender.send(EnvEvent::Finished {
            log,
            checks,
            then_launch,
        });
    });
}

fn run_selected_fix(app: &mut AppState, sender: mpsc::Sender<EnvEvent>) {
    if app.running {
        app.notice = "Stop the session before changing the environment.".into();
        return;
    }
    let Some(check) = app.active_check().cloned() else {
        return;
    };
    if check.id == "game" {
        open_browser_for(app, BrowserTarget::GameDir, BrowserOwner::Prefs);
        app.modal = ModalKind::Browser;
        app.notice = "Select your game folder (or game_scarlett_master.exe).".into();
        return;
    }
    if check.id == "layer" && check.status != checks::Status::Pass {
        open_browser_for(app, BrowserTarget::LayerExe, BrowserOwner::Prefs);
        app.modal = ModalKind::Browser;
        app.notice = format!("Select {}.", app.prefs.fork.exe_name());
        return;
    }
    let Some(fix) = check.fix.clone() else {
        app.notice = "This check has no automatic fix; follow the hint.".into();
        return;
    };
    match fix {
        Fix::Terminal(command) => {
            app.notice = match util::launch_terminal(&command) {
                Ok(()) => "Opened a terminal with the package command.".into(),
                Err(error) => error,
            };
        }
        Fix::Manual(text) => {
            app.notice = text;
        }
        Fix::Auto(action) => {
            if app.env_busy {
                app.notice = "Another preparation is running.".into();
                return;
            }
            app.env_busy = true;
            app.env_progress = format!("{}…", action.label());
            let paths = app.paths.clone();
            let prefs = app.prefs.clone();
            let host_info = app.host_info.clone();
            let host_metrics = app.host_metrics.clone();
            let gamescope = app.gamescope;
            std::thread::spawn(move || {
                let mut log = Vec::new();
                match checks::run_fix(action, &paths, &prefs, &host_info, &mut |message| {
                    log.push(message.clone());
                    let _ = sender.send(EnvEvent::Log(message));
                }) {
                    Ok(message) => log.push(message),
                    Err(error) => log.push(format!("{} failed: {error}", action.label())),
                }
                let checks =
                    checks::run_checks(&paths, &prefs, &host_info, &host_metrics, gamescope);
                let _ = sender.send(EnvEvent::Finished {
                    log,
                    checks,
                    then_launch: false,
                });
            });
        }
    }
}

fn start_session(
    app: &mut AppState,
    child: &mut Option<Session>,
    output: &mut Option<mpsc::Receiver<RunnerEvent>>,
    started_at: &mut Option<Instant>,
    finished_duration: &mut Option<Duration>,
) -> bool {
    if app.running || app.env_busy {
        if app.env_busy {
            app.notice =
                "Environment preparation is already running; wait for it to finish.".into();
        }
        return false;
    }
    let failures = checks::required_failures(&app.checks);
    if !failures.is_empty() {
        let auto_fixable = failures
            .iter()
            .any(|check| matches!(check.fix, Some(Fix::Auto(_))));
        if app.prefs.auto_prepare && auto_fixable {
            app.tab = ActiveTab::Environment;
            app.notice = "Preparing required dependencies before launch…".into();
            return true;
        }
        app.tab = ActiveTab::Environment;
        if let Some(index) = app
            .checks
            .iter()
            .position(|check| check.status == Status::Fail)
        {
            app.check_cursor = index;
        }
        app.notice = format!(
            "{} required dependency failure(s); press [Enter] on the failing check or [P].",
            failures.len()
        );
        return false;
    }
    let (tx, rx) = mpsc::sync_channel(1024);
    match spawn_scarlett(
        LaunchOptions {
            paths: &app.paths,
            prefs: &app.prefs,
            gamescope: app.gamescope,
            display: &app.display,
        },
        tx,
    ) {
        Ok(session) => {
            activate_session(
                app,
                session,
                rx,
                child,
                output,
                started_at,
                finished_duration,
            );
            false
        }
        Err(error) => {
            app.tab = ActiveTab::Environment;
            app.notice = error;
            false
        }
    }
}

fn try_attach_session(
    app: &mut AppState,
    child: &mut Option<Session>,
    output: &mut Option<mpsc::Receiver<RunnerEvent>>,
    started_at: &mut Option<Instant>,
    finished_duration: &mut Option<Duration>,
) -> bool {
    let (tx, rx) = mpsc::sync_channel(1024);
    if let Some(session) = try_attach_scarlett(&app.paths, tx) {
        activate_session(
            app,
            session,
            rx,
            child,
            output,
            started_at,
            finished_duration,
        );
        true
    } else {
        false
    }
}

fn activate_session(
    app: &mut AppState,
    session: Session,
    rx: mpsc::Receiver<RunnerEvent>,
    child: &mut Option<Session>,
    output: &mut Option<mpsc::Receiver<RunnerEvent>>,
    started_at: &mut Option<Instant>,
    finished_duration: &mut Option<Duration>,
) {
    *child = Some(session);
    *output = Some(rx);
    *started_at = Some(Instant::now());
    *finished_duration = None;
    app.stats = RunStats::default();
    app.logs.clear();
    app.advisory_shown_this_run = false;
    app.active_advisory = None;
    app.log_scroll = 0;
    app.elapsed_secs = 0;
    app.running = true;
    app.status_text = "Running".into();
    app.notice.clear();
    refresh_findings(app);
}

fn open_in_os(
    path: &Path,
    label: &'static str,
    results: mpsc::Sender<String>,
) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|error| format!("Invalid path: {error}"))?;
    let mut opener = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not open {label} with xdg-open: {error}"))?;
    std::thread::spawn(move || {
        let message = match opener.wait() {
            Ok(status) if status.success() => format!("Opened {label}"),
            Ok(status) => format!("Could not open {label}: xdg-open {status}"),
            Err(error) => format!("Could not open {label}: {error}"),
        };
        let _ = results.send(message);
    });
    Ok(())
}

fn open_folder_in_fm(path: &str, results: mpsc::Sender<String>) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("no path set".into());
    }
    let path = Path::new(path);
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    open_in_os(target, "folder", results)
}

fn preview_key(key: event::KeyEvent) -> Option<bool> {
    match (key.code, key.kind) {
        (KeyCode::Char('p' | 'P'), KeyEventKind::Release)
        | (
            KeyCode::Modifier(ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl),
            KeyEventKind::Release,
        ) => Some(false),
        (KeyCode::Char('p' | 'P'), KeyEventKind::Press | KeyEventKind::Repeat)
            if key.modifiers == KeyModifiers::CONTROL =>
        {
            Some(true)
        }
        (KeyCode::Modifier(ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl), _) => {
            None
        }
        _ => None,
    }
}

fn is_quit(key: event::KeyEvent, modal: ModalKind) -> bool {
    let modifiers = key.modifiers;
    (modifiers.contains(KeyModifiers::CONTROL)
        && !modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
        && matches!(key.code, KeyCode::Char('c' | 'C')))
        || (modal != ModalKind::Settings
            && modal != ModalKind::Browser
            && modal != ModalKind::Profiles
            && !modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            && matches!(key.code, KeyCode::Char('q' | 'Q')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_keys_are_distinct_from_console_shortcuts() {
        let key = |character, modifiers| event::KeyEvent::new(KeyCode::Char(character), modifiers);
        for modal in [
            ModalKind::None,
            ModalKind::Gamescope,
            ModalKind::ScarlettPort,
            ModalKind::Browser,
            ModalKind::Settings,
            ModalKind::Help,
        ] {
            assert!(is_quit(key('c', KeyModifiers::CONTROL), modal));
            assert!(!is_quit(key('C', KeyModifiers::SHIFT), modal));
            assert!(!is_quit(
                key('c', KeyModifiers::CONTROL | KeyModifiers::ALT),
                modal
            ));
        }
        assert!(is_quit(key('q', KeyModifiers::NONE), ModalKind::Gamescope));
        assert!(!is_quit(key('q', KeyModifiers::NONE), ModalKind::Settings));
        assert!(!is_quit(key('q', KeyModifiers::NONE), ModalKind::Browser));
    }

    #[test]
    fn option_cycles_wrap_around() {
        assert_eq!(
            cycle_str("1440", &["1440", "1080to1440", "4k"]),
            "1080to1440"
        );
        assert_eq!(cycle_str("4k", &["1440", "1080to1440", "4k"]), "1440");
        assert_eq!(cycle_u32(30, &[30, 40, 60, 120]), 40);
        assert_eq!(cycle_u32(120, &[30, 40, 60, 120]), 30);
    }
}
