//! Headless operations beyond the TUI: the safe configuration reset, the deploy
//! preflight scan, and the local agent progress channel that the TUI renders.
//!
//! Everything here is deliberately narrow:
//! - the reset only deletes suite-owned configuration (never prefixes, runtimes,
//!   games, logs or saves);
//! - the preflight only reports, it never deletes;
//! - the agent channel accepts allowlisted codes only and expires on its own.

use crate::config;
use crate::private_files;
use crate::util;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

// ---------------------------------------------------------------------------
// Agent progress channel
// ---------------------------------------------------------------------------

/// The progress file never grows beyond this; a dumped log is rejected whole.
const PROGRESS_MAX_BYTES: u64 = 4096;
/// Progress older than this is stale and hidden. An agent that dies without
/// cleaning up cannot leave a permanent status on screen.
const PROGRESS_TTL: Duration = Duration::from_secs(120);

/// Allowlisted phase codes, mapped to fixed labels by the TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPhase {
    Audit,
    Configure,
    Prepare,
    Launch,
}

impl AgentPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Audit => "AUDIT",
            Self::Configure => "CONFIGURE",
            Self::Prepare => "PREPARE",
            Self::Launch => "LAUNCH",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "audit" => Some(Self::Audit),
            "configure" => Some(Self::Configure),
            "prepare" => Some(Self::Prepare),
            "launch" => Some(Self::Launch),
            _ => None,
        }
    }
}

/// Allowlisted action codes, mapped to fixed labels by the TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentAction {
    ReadDocs,
    Check,
    SetGame,
    SetRuntime,
    Prepare,
    Launch,
    Review,
}

impl AgentAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadDocs => "Reading setup guidance",
            Self::Check => "Checking environment",
            Self::SetGame => "Selecting game folder",
            Self::SetRuntime => "Selecting runtime",
            Self::Prepare => "Preparing dependencies",
            Self::Launch => "Starting game",
            Self::Review => "Reviewing results",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "read_docs" => Some(Self::ReadDocs),
            "check" => Some(Self::Check),
            "set_game" => Some(Self::SetGame),
            "set_runtime" => Some(Self::SetRuntime),
            "prepare" => Some(Self::Prepare),
            "launch" => Some(Self::Launch),
            "review" => Some(Self::Review),
            _ => None,
        }
    }
}

/// Allowlisted outcome codes, mapped to fixed labels by the TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentResult {
    Ready,
    Warning,
    Blocked,
    Done,
}

impl AgentResult {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Environment ready",
            Self::Warning => "Needs attention",
            Self::Blocked => "Waiting for input",
            Self::Done => "Step complete",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "ready" => Some(Self::Ready),
            "warning" => Some(Self::Warning),
            "blocked" => Some(Self::Blocked),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

/// Allowlisted next-step codes, mapped to fixed labels by the TUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentNext {
    AskGame,
    RerunCheck,
    Prepare,
    Report,
}

impl AgentNext {
    pub fn label(self) -> &'static str {
        match self {
            Self::AskGame => "Request game folder",
            Self::RerunCheck => "Run check again",
            Self::Prepare => "Prepare environment",
            Self::Report => "Summarize status",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "ask_game" => Some(Self::AskGame),
            "rerun_check" => Some(Self::RerunCheck),
            "prepare" => Some(Self::Prepare),
            "report" => Some(Self::Report),
            _ => None,
        }
    }
}

/// One parsed progress update. Free text, paths and unknown keys are dropped at
/// parse time, so nothing outside these fields can reach the screen.
#[derive(Clone, Debug)]
pub struct AgentActivity {
    pub phase: AgentPhase,
    pub doing: AgentAction,
    pub result: Option<AgentResult>,
    pub next: Option<AgentNext>,
}

/// Where agents post progress: `$XDG_RUNTIME_DIR/victory-linux-suite/agent-progress.json`,
/// falling back to `~/.cache/victory-linux-suite/agent-progress.json`.
pub fn progress_file_path() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        if root.is_absolute() {
            return Some(root.join("victory-linux-suite/agent-progress.json"));
        }
    }
    util::home_dir().map(|home| home.join(".cache/victory-linux-suite/agent-progress.json"))
}

/// Read and validate the current agent progress, if any.
pub fn read_agent_progress() -> Option<AgentActivity> {
    let path = progress_file_path()?;
    parse_progress(&path, SystemTime::now())
}

fn parse_progress(path: &Path, now: SystemTime) -> Option<AgentActivity> {
    let meta = fs::symlink_metadata(path).ok()?;
    // A symlink could redirect the read anywhere; the handoff contract forbids it.
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.len() > PROGRESS_MAX_BYTES {
        return None;
    }
    // The handoff directory must be private (0700) before anything is displayed.
    let private_dir = path
        .parent()
        .and_then(|dir| fs::metadata(dir).ok())
        .is_some_and(|meta| meta.is_dir() && meta.permissions().mode() & 0o077 == 0);
    if !private_dir {
        return None;
    }
    // Expired updates are ignored: a dead agent cannot leave a stale status up.
    if let Ok(modified) = meta.modified() {
        let stale = match now.duration_since(modified) {
            Ok(age) => age > PROGRESS_TTL,
            // A timestamp in the future (clock skew) is treated as fresh.
            Err(_) => false,
        };
        if stale {
            return None;
        }
    }
    // Refuses symlinks and non-regular files, and tightens the mode to 0600.
    let raw = private_files::read_config(path).ok()?;
    if raw.len() as u64 > PROGRESS_MAX_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(&raw).ok()?;
    let code = |key: &str| {
        value
            .get(key)
            .and_then(|entry| entry.as_str())
            .unwrap_or_default()
    };
    Some(AgentActivity {
        phase: AgentPhase::from_code(code("phase"))?,
        doing: AgentAction::from_code(code("doing"))?,
        result: AgentResult::from_code(code("result")),
        next: AgentNext::from_code(code("next")),
    })
}

// ---------------------------------------------------------------------------
// Safe configuration reset
// ---------------------------------------------------------------------------

/// What a configuration reset would do, before anything is deleted.
pub struct ResetPlan {
    pub config_root: PathBuf,
    /// Existing suite-owned items that will be deleted.
    pub remove: Vec<PathBuf>,
    /// Entries inside the config root that the suite does not own; left alone.
    pub untouched: Vec<PathBuf>,
}

fn build_reset_plan(root: &Path) -> ResetPlan {
    let mut remove = Vec::new();
    let config_file = root.join("config.json");
    if config_file.is_file() {
        remove.push(config_file);
    }
    let profiles_dir = root.join("profiles");
    if profiles_dir.is_dir() {
        remove.push(profiles_dir);
    }
    if let Some(progress) = progress_file_path() {
        if progress.exists() {
            remove.push(progress);
        }
    }
    let untouched = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| !remove.iter().any(|item| item == path))
        .collect();
    ResetPlan {
        config_root: root.to_path_buf(),
        remove,
        untouched,
    }
}

pub fn plan_config_reset() -> Option<ResetPlan> {
    config::config_root().map(|root| build_reset_plan(&root))
}

pub fn apply_config_reset(plan: &ResetPlan) -> Result<(), String> {
    for item in &plan.remove {
        let result = if item.is_dir() {
            fs::remove_dir_all(item)
        } else {
            fs::remove_file(item)
        };
        if let Err(error) = result {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("could not remove {}: {error}", item.display()));
            }
        }
    }
    // Remove the directory itself only when nothing else is left inside; the
    // entries listed as untouched survive with their directory.
    let _ = fs::remove_dir(&plan.config_root);
    Ok(())
}

/// Print the reset plan; delete only when `apply` is set.
pub fn reset_command(apply: bool) -> Result<(), Box<dyn std::error::Error>> {
    let Some(plan) = plan_config_reset() else {
        println!("victory-linux-suite // configuration reset");
        println!("Nothing to reset: the suite has no configuration directory here.");
        return Ok(());
    };
    println!("victory-linux-suite // configuration reset");
    if plan.remove.is_empty() {
        println!("  nothing to remove — the configuration is already clean.");
    }
    for item in &plan.remove {
        println!("  remove  {}", util::display_path(item));
    }
    for item in &plan.untouched {
        println!("  leave   {} (not suite-owned)", util::display_path(item));
    }
    if let Some(state) = config::state_root() {
        println!(
            "  keep    {} (logs, controls, reports, layer home, saves)",
            util::display_path(&state)
        );
    }
    if let Some(data) = config::data_root() {
        println!(
            "  keep    {} (dedicated Wine prefix — never removed by the reset)",
            util::display_path(&data)
        );
    }
    if let Some(cache) = util::cache_dir("victory-linux-suite") {
        println!(
            "  keep    {} (downloaded artifacts, re-fetched on demand)",
            util::display_path(&cache)
        );
    }
    println!("  keep    any Wine prefix, the ScarlettPort runtime and game folders");
    if !apply {
        println!("\nDry run — nothing was deleted. Re-run with --yes to apply.");
        return Ok(());
    }
    apply_config_reset(&plan)?;
    println!("\nConfiguration reset complete. The suite starts with defaults on the next launch.");
    Ok(())
}

// ---------------------------------------------------------------------------
// Deploy preflight
// ---------------------------------------------------------------------------

/// Directories that never belong in a source archive and are skipped by the scan.
const SKIPPED_DIRS: [&str; 4] = [".git", "target", "dist", "node_modules"];
/// Untracked files above this size are flagged for review.
const LARGE_FILE_BYTES: u64 = 10 << 20;
/// Files above this size are blocked outright.
const BLOCKING_FILE_BYTES: u64 = 50 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreflightSeverity {
    Block,
    Warn,
    Info,
}

impl PreflightSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "BLOCK",
            Self::Warn => "WARN",
            Self::Info => "INFO",
        }
    }
}

#[derive(Debug)]
pub struct PreflightFinding {
    pub severity: PreflightSeverity,
    pub category: &'static str,
    pub path: String,
    pub detail: String,
}

#[derive(Debug)]
pub struct PreflightReport {
    pub root: PathBuf,
    pub scanned: usize,
    pub excluded: Vec<&'static str>,
    pub findings: Vec<PreflightFinding>,
}

impl PreflightReport {
    pub fn count(&self, severity: PreflightSeverity) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.severity == severity)
            .count()
    }
}

struct Candidate {
    rel: String,
    tracked: bool,
    /// `None` when the file is tracked but absent from the worktree (a pending
    /// deletion, which is not a leak).
    size: Option<u64>,
}

/// Scan `root` for private data that would ship in a source archive. Files
/// ignored by git (build outputs, caches) are excluded from the listing and
/// only reported as informational reminders.
pub fn preflight_scan(root: &Path) -> PreflightReport {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut findings = Vec::new();
    let (candidates, used_git) = collect_candidates(&root);
    if !used_git {
        findings.push(PreflightFinding {
            severity: PreflightSeverity::Info,
            category: "git",
            path: String::new(),
            detail: "git is unavailable here; a plain directory scan was used instead".into(),
        });
    }
    for candidate in &candidates {
        if candidate.size.is_none() {
            if candidate.tracked {
                findings.push(PreflightFinding {
                    severity: PreflightSeverity::Info,
                    category: "missing",
                    path: candidate.rel.clone(),
                    detail: "tracked file absent from the worktree (deletion pending commit)"
                        .into(),
                });
            }
            continue;
        }
        if let Some(finding) = classify(&candidate.rel, candidate.tracked, candidate.size) {
            findings.push(finding);
        } else if !candidate.tracked {
            findings.push(PreflightFinding {
                severity: PreflightSeverity::Warn,
                category: "untracked",
                path: candidate.rel.clone(),
                detail: "untracked file — it would ship with a blanket `git add`; add it deliberately or ignore it".into(),
            });
        }
    }
    for name in ["target", "dist"] {
        if root.join(name).is_dir() {
            let covered = fs::read_to_string(root.join(".gitignore"))
                .map(|raw| {
                    raw.lines()
                        .any(|line| line.trim().trim_start_matches('/').trim() == name)
                })
                .unwrap_or(false);
            findings.push(PreflightFinding {
                severity: if covered {
                    PreflightSeverity::Info
                } else {
                    PreflightSeverity::Warn
                },
                category: "build",
                path: name.to_string(),
                detail: if covered {
                    "build artifact on disk — ignored by git, never package it".into()
                } else {
                    "build artifact on disk and NOT covered by .gitignore".into()
                },
            });
        }
    }
    findings.sort_by(|left, right| {
        (left.severity, left.path.as_str()).cmp(&(right.severity, right.path.as_str()))
    });
    let excluded = SKIPPED_DIRS
        .iter()
        .copied()
        .filter(|name| root.join(name).is_dir())
        .collect();
    PreflightReport {
        root,
        scanned: candidates.len(),
        excluded,
        findings,
    }
}

/// Tracked files plus untracked-but-not-ignored files: exactly what a source
/// archive or a blanket `git add` would include. Falls back to a plain walk
/// when git is unavailable.
fn collect_candidates(root: &Path) -> (Vec<Candidate>, bool) {
    let tracked = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .stdin(Stdio::null())
        .output();
    let others = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .stdin(Stdio::null())
        .output();
    if let (Ok(tracked), Ok(others)) = (tracked, others) {
        if tracked.status.success() && others.status.success() {
            let mut candidates = Vec::new();
            for (list, is_tracked) in [(tracked.stdout, true), (others.stdout, false)] {
                for path in list.split(|byte| *byte == 0) {
                    if path.is_empty() {
                        continue;
                    }
                    let rel = String::from_utf8_lossy(path).into_owned();
                    let size = fs::metadata(root.join(&rel))
                        .ok()
                        .filter(|meta| meta.is_file())
                        .map(|meta| meta.len());
                    candidates.push(Candidate {
                        rel,
                        tracked: is_tracked,
                        size,
                    });
                }
            }
            return (candidates, true);
        }
    }
    (walk_without_git(root), false)
}

fn walk_without_git(root: &Path) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if meta.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| SKIPPED_DIRS.contains(&name));
                if !skip {
                    stack.push(path);
                }
            } else if meta.is_file() {
                candidates.push(Candidate {
                    rel,
                    tracked: false,
                    size: Some(meta.len()),
                });
            }
        }
    }
    candidates
}

fn classify(rel: &str, tracked: bool, size: Option<u64>) -> Option<PreflightFinding> {
    let lower = rel.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let finding = |severity: PreflightSeverity, category: &'static str, detail: &str| {
        Some(PreflightFinding {
            severity,
            category,
            path: rel.to_string(),
            detail: detail.into(),
        })
    };
    // Credentials and secrets.
    if name == ".env"
        || name == ".envrc"
        || name.starts_with(".env.")
        || name.ends_with(".pem")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
        || name.ends_with(".key")
        || name.starts_with("id_rsa")
        || name == ".netrc"
        || name.contains("credential")
        || name.contains("password")
        || name.contains("passwd")
        || name.contains("secret")
    {
        return finding(
            PreflightSeverity::Block,
            "credentials",
            "credential or secret material must never ship",
        );
    }
    // Windows payloads: the suite distributes sources only, never runtimes or games.
    if name.ends_with(".exe")
        || name.ends_with(".dll")
        || name.ends_with(".msi")
        || name.contains("scarlettport-runtime")
    {
        return finding(
            PreflightSeverity::Block,
            "binary",
            "Windows binary or runtime payload — the user brings their own",
        );
    }
    // Wine prefix contents.
    if name == "system.reg"
        || name == "user.reg"
        || name == "userdef.reg"
        || lower.contains("drive_c/")
    {
        return finding(
            PreflightSeverity::Block,
            "prefix",
            "Wine prefix data — personal and machine-specific",
        );
    }
    // Private logs.
    if name.ends_with(".log") || lower.contains("/logs/") {
        return finding(
            if tracked {
                PreflightSeverity::Block
            } else {
                PreflightSeverity::Warn
            },
            "log",
            "log output — session data, never publish",
        );
    }
    // Partial downloads.
    if name.ends_with(".part") {
        return finding(
            PreflightSeverity::Warn,
            "download",
            "partial download — incomplete and never shippable",
        );
    }
    // Local configuration.
    if name == "config.json"
        || name.ends_with(".local")
        || name.ends_with(".local.json")
        || name.starts_with("settings.local")
    {
        return finding(
            PreflightSeverity::Warn,
            "config",
            "local configuration — suite settings live in the XDG directories",
        );
    }
    // Images: tracked captures are the documented screenshots; anything else
    // needs a deliberate decision before it ships.
    if name.ends_with(".png")
        || name.ends_with(".jpg")
        || name.ends_with(".jpeg")
        || name.ends_with(".gif")
        || name.ends_with(".webp")
    {
        return if tracked {
            None
        } else {
            finding(
                PreflightSeverity::Warn,
                "image",
                "untracked image — confirm it is a documented capture, not a test shot",
            )
        };
    }
    // Oversized content.
    if let Some(size) = size {
        if size > BLOCKING_FILE_BYTES {
            return finding(
                PreflightSeverity::Block,
                "large",
                "oversized content — the archive ships sources only",
            );
        }
        if size > LARGE_FILE_BYTES {
            return finding(
                PreflightSeverity::Warn,
                "large",
                "large file — verify it belongs in the source archive",
            );
        }
    }
    None
}

/// Print the scan report; exit non-zero when something must be resolved.
pub fn preflight_command(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let report = preflight_scan(root);
    println!("victory-linux-suite // deploy preflight");
    println!("root: {}", report.root.display());
    if report.excluded.is_empty() {
        println!("scan excludes: .git (plus target/, dist/, node_modules/ when present)");
    } else {
        println!(
            "scan excludes: {} — never package these",
            report.excluded.join(", ")
        );
    }
    for finding in &report.findings {
        println!(
            "  {:<5} {:<11} {} — {}",
            finding.severity.label(),
            finding.category,
            finding.path,
            finding.detail
        );
    }
    let block = report.count(PreflightSeverity::Block);
    let warn = report.count(PreflightSeverity::Warn);
    let info = report.count(PreflightSeverity::Info);
    println!(
        "\nsummary: {} file(s) scanned · {} block · {} warn · {} info",
        report.scanned, block, warn, info
    );
    if block + warn > 0 {
        Err(format!(
            "preflight flagged {block} blocking and {warn} review item(s); resolve them before packaging (nothing was deleted)"
        )
        .into())
    } else {
        println!("Nothing flagged: the source tree is safe to package.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::DirBuilder;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scarlett-ops-{}-{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&dir);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .unwrap();
        // DirBuilder only applies the mode when creating; re-tighten for good measure.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn write_private(dir: &Path, name: &str, body: &str, dir_mode: u32) -> PathBuf {
        DirBuilder::new()
            .recursive(true)
            .mode(dir_mode)
            .create(dir)
            .unwrap();
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        path
    }

    #[test]
    fn progress_codes_map_to_fixed_labels() {
        let dir = temp_root("progress-ok");
        let path = write_private(
            &dir,
            "agent-progress.json",
            r#"{"phase":"audit","doing":"check","result":"warning","next":"ask_game"}"#,
            0o700,
        );
        let activity = parse_progress(&path, SystemTime::now()).expect("valid update");
        assert_eq!(activity.phase, AgentPhase::Audit);
        assert_eq!(activity.phase.label(), "AUDIT");
        assert_eq!(activity.doing.label(), "Checking environment");
        assert_eq!(activity.result.unwrap().label(), "Needs attention");
        assert_eq!(activity.next.unwrap().label(), "Request game folder");
    }

    #[test]
    fn progress_free_text_and_unknown_codes_are_dropped() {
        let dir = temp_root("progress-leak");
        let path = write_private(
            &dir,
            "agent-progress.json",
            r#"{"phase":"audit","doing":"check","note":"/home/someone/secret.log","result":"nope"}"#,
            0o700,
        );
        let activity = parse_progress(&path, SystemTime::now()).expect("valid update");
        assert_eq!(activity.doing.label(), "Checking environment");
        // Unknown result codes render as nothing at all.
        assert!(activity.result.is_none());
        assert!(activity.next.is_none());
    }

    #[test]
    fn progress_requires_phase_and_doing() {
        let dir = temp_root("progress-min");
        let path = write_private(&dir, "agent-progress.json", r#"{"phase":"audit"}"#, 0o700);
        assert!(parse_progress(&path, SystemTime::now()).is_none());
    }

    #[test]
    fn progress_rejects_oversized_files() {
        let dir = temp_root("progress-big");
        let body = format!(
            r#"{{"phase":"audit","doing":"check","pad":"{}"}}"#,
            "x".repeat(5000)
        );
        let path = write_private(&dir, "agent-progress.json", &body, 0o700);
        assert!(parse_progress(&path, SystemTime::now()).is_none());
    }

    #[test]
    fn progress_expires_after_the_ttl() {
        let dir = temp_root("progress-stale");
        let path = write_private(
            &dir,
            "agent-progress.json",
            r#"{"phase":"launch","doing":"launch"}"#,
            0o700,
        );
        let future = SystemTime::now()
            .checked_add(Duration::from_secs(121))
            .unwrap();
        assert!(parse_progress(&path, future).is_none());
        assert!(parse_progress(&path, SystemTime::now()).is_some());
    }

    #[test]
    fn progress_requires_a_private_directory() {
        let dir = temp_root("progress-open");
        let open = dir.join("open");
        DirBuilder::new().mode(0o755).create(&open).unwrap();
        let path = write_private(
            &open,
            "agent-progress.json",
            r#"{"phase":"audit","doing":"check"}"#,
            0o755,
        );
        assert!(parse_progress(&path, SystemTime::now()).is_none());
    }

    #[test]
    fn reset_plan_removes_only_suite_owned_items() {
        let dir = temp_root("reset");
        fs::create_dir_all(dir.join("profiles")).unwrap();
        fs::write(dir.join("config.json"), "{}").unwrap();
        fs::write(dir.join("profiles/night.json"), "{}").unwrap();
        fs::write(dir.join("my-notes.txt"), "keep me").unwrap();
        let plan = build_reset_plan(&dir);
        assert!(plan
            .remove
            .iter()
            .any(|item| item.file_name().unwrap() == "config.json"));
        assert!(plan
            .remove
            .iter()
            .any(|item| item.file_name().unwrap() == "profiles"));
        assert!(plan
            .untouched
            .iter()
            .any(|item| item.file_name().unwrap() == "my-notes.txt"));
        apply_config_reset(&plan).unwrap();
        assert!(!dir.join("config.json").exists());
        assert!(!dir.join("profiles").exists());
        // Anything not suite-owned survives, with its directory.
        assert!(dir.join("my-notes.txt").exists());
    }

    #[test]
    fn preflight_flags_private_data_and_excludes_build_outputs() {
        let dir = temp_root("preflight");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join(".gitignore"), "/target\n/dist\n*.part\n").unwrap();
        fs::write(dir.join("credentials.txt"), "token").unwrap();
        fs::write(dir.join("layer.log"), "session data").unwrap();
        fs::write(dir.join("ScarlettPort-Runtime.exe"), "MZ").unwrap();
        fs::write(dir.join("test-shot.png"), "png").unwrap();
        fs::write(dir.join("main.rs"), "fn main() {}").unwrap();
        let big = dir.join("blob.bin");
        fs::File::create(&big)
            .unwrap()
            .set_len(BLOCKING_FILE_BYTES + 1)
            .unwrap();
        let report = preflight_scan(&dir);
        let has = |severity: PreflightSeverity, category: &str, path: &str| {
            report.findings.iter().any(|finding| {
                finding.severity == severity && finding.category == category && finding.path == path
            })
        };
        assert!(has(
            PreflightSeverity::Block,
            "credentials",
            "credentials.txt"
        ));
        assert!(has(
            PreflightSeverity::Block,
            "binary",
            "ScarlettPort-Runtime.exe"
        ));
        assert!(has(PreflightSeverity::Block, "large", "blob.bin"));
        assert!(has(PreflightSeverity::Warn, "log", "layer.log"));
        assert!(has(PreflightSeverity::Warn, "image", "test-shot.png"));
        assert!(has(PreflightSeverity::Warn, "untracked", "main.rs"));
        assert!(has(PreflightSeverity::Info, "build", "target"));
        assert_eq!(report.count(PreflightSeverity::Block), 3);
    }

    #[test]
    fn tracked_images_and_sources_are_not_flagged() {
        let dir = temp_root("preflight-tracked");
        fs::write(dir.join("README.md"), "doc").unwrap();
        let candidates = vec![Candidate {
            rel: "screenshots/tui.gif".into(),
            tracked: true,
            size: Some(1000),
        }];
        for candidate in &candidates {
            assert!(classify(&candidate.rel, candidate.tracked, candidate.size).is_none());
        }
        let _ = dir;
    }
}
