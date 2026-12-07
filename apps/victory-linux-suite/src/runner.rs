use crate::checks::ScarlettPaths;
use crate::config::Prefs;
use crate::suite;
use crate::util;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::SyncSender;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayOptions {
    pub preset_idx: usize,
    pub game_w: u32,
    pub game_h: u32,
    pub win_w: u32,
    pub win_h: u32,
    pub fsr: bool,
    pub fullscreen: bool,
    pub fps_limit: u32,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            preset_idx: 0,
            game_w: 1280,
            game_h: 720,
            win_w: 1280,
            win_h: 720,
            fsr: false,
            fullscreen: false,
            fps_limit: 0,
        }
    }
}

impl DisplayOptions {
    pub fn preset_name(&self) -> &'static str {
        match self.preset_idx {
            1 => "upscale",
            2 => "1080p",
            _ => "small",
        }
    }

    pub fn cycle_preset(&mut self) {
        self.preset_idx = (self.preset_idx + 1) % 3;
        match self.preset_idx {
            0 => {
                self.game_w = 1280;
                self.game_h = 720;
                self.win_w = 1280;
                self.win_h = 720;
                self.fsr = false;
            }
            1 => {
                self.game_w = 1280;
                self.game_h = 720;
                self.win_w = 1920;
                self.win_h = 1080;
                self.fsr = true;
            }
            _ => {
                self.game_w = 1920;
                self.game_h = 1080;
                self.win_w = 1920;
                self.win_h = 1080;
                self.fsr = false;
            }
        }
    }

    pub fn cycle_fps(&mut self) {
        self.fps_limit = match self.fps_limit {
            0 => 30,
            30 => 60,
            _ => 0,
        };
    }
}

pub enum RunnerEvent {
    Line(String),
}

pub struct Session {
    child: Child,
    stopped: bool,
    monitor: Option<ScarlettProcessMonitor>,
    /// True when `child` is a placeholder (`sleep`) and the real work is an already
    /// running process the monitor tracks. Then only the monitor decides the end.
    attached: bool,
    /// The runtime's wineserver, used to release file handles that survive a
    /// SIGKILL of the process group.
    wineserver: Option<PathBuf>,
    prefix: PathBuf,
}

/// ScarlettPort's layer is a normal `ScarlettPort-Runtime.exe`: the game runs in the same Wine
/// session, sometimes as a separate process. Track both so the session ends when
/// the layer is gone and a panic button can stop every owned process.
struct ScarlettProcessMonitor {
    layer_comm: String,
    layer_needle: String,
    game_comm: String,
    game_needle: Option<String>,
    tx: SyncSender<RunnerEvent>,
    started_at: Instant,
    last_scan: Instant,
    last_layer_pids: Vec<u32>,
    last_game_pids: Vec<u32>,
    baseline_pids: Vec<u32>,
    owned_pids: Vec<u32>,
    saw_layer: bool,
    saw_game: bool,
    last_report: String,
}

fn comm_for(name: &str) -> String {
    name.to_ascii_lowercase().chars().take(15).collect()
}

impl ScarlettProcessMonitor {
    fn new(layer: &Path, game_exe: Option<&Path>, tx: SyncSender<RunnerEvent>) -> Self {
        // Under Wine the process `comm` is the thread name ("main"), not the exe, so the
        // process is matched by its command line: the exe's file name is the needle.
        let layer_needle = layer
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.to_ascii_lowercase())
            .unwrap_or_default();
        let layer_comm = layer
            .file_name()
            .and_then(|name| name.to_str())
            .map(comm_for)
            .unwrap_or_else(|| comm_for("ScarlettPort-Runtime.exe"));
        let (game_comm, game_needle) = game_exe
            .and_then(|exe| exe.file_name())
            .and_then(|name| name.to_str())
            .map(|name| (comm_for(name), Some(name.to_ascii_lowercase())))
            .unwrap_or_default();
        let mut baseline_pids = matching_processes(&layer_comm, &[&layer_needle]);
        if let Some(needle) = game_needle.as_deref() {
            baseline_pids.extend(matching_processes(&game_comm, &[needle]));
        }
        Self {
            layer_comm,
            layer_needle,
            game_comm,
            game_needle,
            tx,
            started_at: Instant::now(),
            last_scan: Instant::now() - Duration::from_secs(1),
            last_layer_pids: Vec::new(),
            last_game_pids: Vec::new(),
            baseline_pids,
            owned_pids: Vec::new(),
            saw_layer: false,
            saw_game: false,
            last_report: String::new(),
        }
    }

    fn scan(&mut self) -> (Vec<u32>, Vec<u32>) {
        if self.last_scan.elapsed() < Duration::from_millis(500) {
            return (self.last_layer_pids.clone(), self.last_game_pids.clone());
        }
        self.last_scan = Instant::now();
        let layer = matching_processes(&self.layer_comm, &[&self.layer_needle]);
        let game = match self.game_needle.as_deref() {
            Some(needle) if !self.game_comm.is_empty() => {
                matching_processes(&self.game_comm, &[needle])
            }
            _ => Vec::new(),
        };
        for pid in layer.iter().chain(game.iter()) {
            if !self.baseline_pids.contains(pid) && !self.owned_pids.contains(pid) {
                self.owned_pids.push(*pid);
            }
        }
        self.last_layer_pids = layer.clone();
        self.last_game_pids = game.clone();
        (layer, game)
    }

    fn poll(&mut self) -> (bool, bool) {
        let (layer, game) = self.scan();
        let layer_alive = !layer.is_empty();
        let game_alive = !game.is_empty();
        self.saw_layer |= layer_alive;
        let (fork_label, exe_label) = if self.layer_needle.eq_ignore_ascii_case("darner.exe") {
            ("Darner", "darner.exe")
        } else {
            ("ScarlettPort", "ScarlettPort-Runtime.exe")
        };
        let report = if game_alive {
            self.saw_game = true;
            format!("{fork_label} layer running the title (PID {})", game[0])
        } else if layer_alive {
            format!(
                "{fork_label} layer active (PID {}); the title is loading",
                layer[0]
            )
        } else if !self.saw_layer {
            if self.started_at.elapsed() < Duration::from_secs(30) {
                format!("Starting {fork_label} under Wine/Proton; waiting for {exe_label}")
            } else {
                format!("{exe_label} was not detected; check the layer path and the log stream")
            }
        } else if self.saw_game {
            format!("{fork_label} layer and the title have exited")
        } else {
            format!("{fork_label} layer exited before the title appeared")
        };
        if report != self.last_report {
            let _ = self
                .tx
                .try_send(RunnerEvent::Line(format!("[process monitor] {report}")));
            self.last_report = report;
        }
        (layer_alive, game_alive)
    }

    fn terminate_owned(&mut self, include_baseline: bool) {
        for pid in self.live_processes() {
            if (include_baseline || !self.baseline_pids.contains(&pid))
                && !self.owned_pids.contains(&pid)
            {
                self.owned_pids.push(pid);
            }
        }
        let live = self.live_processes();
        for pid in self.owned_pids.iter().rev() {
            if live.contains(pid) {
                unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
            }
        }
        thread::sleep(Duration::from_millis(500));
        let live = self.live_processes();
        for pid in self.owned_pids.iter().rev() {
            if live.contains(pid) {
                unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
            }
        }
    }

    fn live_processes(&self) -> Vec<u32> {
        let mut pids = matching_processes(&self.layer_comm, &[&self.layer_needle]);
        if let Some(needle) = self.game_needle.as_deref() {
            if !self.game_comm.is_empty() {
                pids.extend(matching_processes(&self.game_comm, &[needle]));
            }
        }
        pids
    }
}

fn matching_processes(comm_name: &str, command_needles: &[&str]) -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let wanted_comm = comm_name.to_ascii_lowercase();
    entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
            let base = entry.path();
            let command = fs::read(base.join("cmdline")).ok()?;
            let command = String::from_utf8_lossy(&command)
                .replace('\0', " ")
                .to_ascii_lowercase();
            let comm = fs::read_to_string(base.join("comm")).ok()?;
            let comm_lower = comm.trim().to_ascii_lowercase();
            if !command_needles.is_empty() {
                // Wrapper processes (gamescope, start.exe, victory-linux-suite) carry the
                // target exe name in their argv even after the runtime itself has exited.
                if matches!(
                    comm_lower.as_str(),
                    "gamescopereaper" | "gamescope" | "gamescope-wl" | "start.exe"
                ) || comm_lower.starts_with("victory-linux-")
                {
                    return None;
                }
                // Under Wine the exe's `comm` is the main thread's name, so the command
                // line is the reliable match; an empty needle is never a match.
                return command_needles
                    .iter()
                    .any(|needle| !needle.is_empty() && command.contains(needle))
                    .then_some(pid);
            }
            (comm_lower == wanted_comm).then_some(pid)
        })
        .collect()
}

impl Session {
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(monitor) = self.monitor.as_mut() {
            let (layer_alive, game_alive) = monitor.poll();
            let child_status = self.child.try_wait()?;
            if self.attached {
                // The child is a `sleep`: only the tracked process ends the session.
                if layer_alive || game_alive {
                    return Ok(None);
                }
                self.stopped = true;
                return Ok(Some(
                    child_status.unwrap_or_else(|| ExitStatus::from_raw(0)),
                ));
            }
            // The real child (wine) is authoritative. Ending the session just because the
            // monitor has not seen the runtime yet (it scans every 500 ms) would kill a run
            // that is still starting up, so wait for the child to exit first.
            if child_status.is_some() && !(layer_alive || game_alive) {
                self.stopped = true;
                return Ok(child_status);
            }
            return Ok(None);
        }
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { info.assume_init().si_pid() } == 0 {
            Ok(None)
        } else {
            self.stop().map(Some)
        }
    }

    pub fn stop(&mut self) -> io::Result<ExitStatus> {
        if self.stopped {
            return self.child.wait();
        }
        let result = unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) };
        if result == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        if let Some(monitor) = self.monitor.as_mut() {
            monitor.terminate_owned(self.attached);
        }
        self.kill_wineserver();
        self.stopped = true;
        self.child.wait()
    }

    /// Stop the prefix's wineserver so it drops the file handles it kept after
    /// the process group was killed.
    fn kill_wineserver(&self) {
        let Some(server) = self.wineserver.as_deref() else {
            return;
        };
        let _ = Command::new(server)
            .arg("-k")
            .env("WINEPREFIX", &self.prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub struct LaunchOptions<'a> {
    pub paths: &'a ScarlettPaths,
    pub prefs: &'a Prefs,
    pub gamescope: bool,
    pub display: &'a DisplayOptions,
}

fn attach_session(
    paths: &ScarlettPaths,
    monitor: ScarlettProcessMonitor,
    tx: SyncSender<RunnerEvent>,
) -> Result<Session, String> {
    let wineserver = util::sibling_wine_tool(&paths.wine, "wineserver");
    let prefix = paths.prefix.clone();
    let child = Command::new("sleep")
        .arg("infinity")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            format!("Could not attach to the existing ScarlettPort process: {error}")
        })?;
    let log_file = paths.layer_log_file();
    thread::spawn(move || tail_file(log_file, tx));
    Ok(Session {
        child,
        stopped: false,
        monitor: Some(monitor),
        attached: true,
        wineserver,
        prefix,
    })
}

/// Attach to an already-running ScarlettPort layer or title process without launching one.
pub fn try_attach_scarlett(paths: &ScarlettPaths, tx: SyncSender<RunnerEvent>) -> Option<Session> {
    let layer_exe = fs::canonicalize(&paths.layer_exe)
        .ok()
        .filter(|path| path.is_file())?;
    let mut monitor =
        ScarlettProcessMonitor::new(&layer_exe, paths.game_exe.as_deref(), tx.clone());
    let (layer_already_open, game_already_open) = monitor.poll();
    if layer_already_open || game_already_open {
        attach_session(paths, monitor, tx).ok()
    } else {
        None
    }
}

pub fn spawn_scarlett(
    options: LaunchOptions<'_>,
    tx: SyncSender<RunnerEvent>,
) -> Result<Session, String> {
    let LaunchOptions {
        paths,
        prefs,
        gamescope,
        display,
    } = options;
    let layer_exe = fs::canonicalize(&paths.layer_exe)
        .ok()
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            format!(
                "the {} runtime ({}) is missing; set --runtime-exe or pick it with [F] / [O]",
                paths.fork.label(),
                paths.fork.exe_name()
            )
        })?;
    if paths.wine.trim().is_empty() || !util::executable(Path::new(&paths.wine)) {
        return Err("Wine/Proton is missing or not executable; set --wine".into());
    }
    if !paths.prefix.join("system.reg").is_file() {
        return Err("The Wine prefix is not initialized; press [P] on the Environment tab".into());
    }
    if paths
        .game_exe
        .as_ref()
        .filter(|path| path.is_file())
        .is_none()
    {
        return Err("Select your game folder first".into());
    }

    suite::ensure_controls(paths)?;
    fs::create_dir_all(&paths.state_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&paths.logs_dir).map_err(|error| error.to_string())?;

    let wine = paths.wine.clone();
    let wineserver = util::sibling_wine_tool(&wine, "wineserver");
    let prefix = paths.prefix.clone();
    let mut monitor =
        ScarlettProcessMonitor::new(&layer_exe, paths.game_exe.as_deref(), tx.clone());
    let (layer_already_open, game_already_open) = monitor.poll();
    if layer_already_open || game_already_open {
        return attach_session(paths, monitor, tx);
    }

    let mut args: Vec<String> = Vec::new();
    let program = if gamescope {
        let gamescope = util::find_in_path(&["gamescope"])
            .ok_or_else(|| "gamescope not found on PATH; disable it in [G]".to_string())?;
        args.extend([
            "-w".into(),
            display.game_w.to_string(),
            "-h".into(),
            display.game_h.to_string(),
            "-W".into(),
            display.win_w.to_string(),
            "-H".into(),
            display.win_h.to_string(),
        ]);
        if display.fsr {
            args.extend(["-F".into(), "fsr".into()]);
        }
        if display.fullscreen {
            args.push("-f".into());
        }
        if display.fps_limit > 0 {
            args.extend(["--framerate-limit".into(), display.fps_limit.to_string()]);
        }
        args.push("--".into());
        args.push(wine.clone());
        gamescope.to_string_lossy().into_owned()
    } else {
        wine.clone()
    };
    args.push(layer_exe.to_string_lossy().into_owned());
    args.extend(suite::play_args(prefs, paths)?);

    let work_dir = if paths.runtime_dir.is_dir() {
        paths.runtime_dir.clone()
    } else {
        layer_exe.parent().unwrap_or(Path::new("/")).to_path_buf()
    };
    let mut command = Command::new(&program);
    command
        .args(&args)
        .current_dir(&work_dir)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    suite::apply_env(&mut command, prefs, paths);
    if std::env::var_os("VICTORY_LINUX_SUITE_DEBUG").is_some() {
        eprintln!("[debug] program = {program}");
        eprintln!("[debug] args    = {args:?}");
        eprintln!("[debug] cwd     = {}", work_dir.display());
        for (key, value) in suite::settings(prefs, paths) {
            eprintln!("[debug] env {key}={value}");
        }
        for raw in &prefs.extra_env {
            eprintln!("[debug] env+ {raw}");
        }
    }
    let mut child = command.spawn().map_err(|error| {
        format!(
            "Could not start {} with {}: {error}",
            paths.fork.label(),
            if gamescope {
                "Gamescope"
            } else {
                "Wine/Proton"
            }
        )
    })?;

    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || read_output(stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        thread::spawn(move || read_output(stderr, tx));
    }
    let log_tx = tx.clone();
    let log_file = paths.layer_log_file();
    thread::spawn(move || tail_file(log_file, log_tx));

    Ok(Session {
        child,
        stopped: false,
        monitor: Some(monitor),
        attached: false,
        wineserver,
        prefix,
    })
}

/// Follow the runtime's own log file (`SCARLETT_LOG_FILE`) from the start, forwarding
/// every line the runtime writes.
fn tail_file(path: PathBuf, tx: SyncSender<RunnerEvent>) {
    let mut offset = 0u64;
    loop {
        if let Ok(mut file) = fs::File::open(&path) {
            if file.seek(SeekFrom::Start(offset)).is_ok() {
                let mut reader = BufReader::new(file);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            offset = offset.saturating_add(line.len() as u64);
                            while line.ends_with('\n') || line.ends_with('\r') {
                                line.pop();
                            }
                            if tx.send(RunnerEvent::Line(line)).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn read_output(stream: impl Read, tx: SyncSender<RunnerEvent>) {
    const MAX_LINE: usize = 64 * 1024;
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let Ok(count) = reader
            .by_ref()
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut bytes)
        else {
            break;
        };
        if count == 0 {
            break;
        }
        let line = if count > MAX_LINE {
            if !bytes.ends_with(b"\n") && reader.skip_until(b'\n').is_err() {
                break;
            }
            "[log line hidden: too long]".into()
        } else {
            let bytes = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
            let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
            String::from_utf8_lossy(bytes).into_owned()
        };
        if line.contains(":fixme:") {
            continue;
        }
        if tx.send(RunnerEvent::Line(line)).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn long_line_is_discarded_without_emitting_fragments() {
        let input = format!("{} path=/tmp/example\nnext line\n", "x".repeat(70 * 1024));
        let (tx, rx) = mpsc::sync_channel(2);
        read_output(input.as_bytes(), tx);
        let lines: Vec<_> = rx.into_iter().map(|RunnerEvent::Line(line)| line).collect();
        assert_eq!(lines, ["[log line hidden: too long]", "next line"]);
    }

    #[test]
    fn display_presets_are_consistent() {
        let mut display = DisplayOptions::default();
        assert_eq!((display.game_w, display.win_w), (1280, 1280));
        display.cycle_preset();
        assert_eq!(
            (display.game_w, display.win_w, display.fsr),
            (1280, 1920, true)
        );
        display.cycle_preset();
        assert_eq!((display.game_w, display.win_w), (1920, 1920));
    }

    #[test]
    fn comm_names_are_truncated_like_proc() {
        assert_eq!(comm_for("ScarlettPort-Runtime.exe"), "scarlettport-ru");
        assert_eq!(comm_for("scarlett.exe"), "scarlett.exe");
        assert_eq!(comm_for("a_very_long_game.exe"), "a_very_long_gam");
    }
}
