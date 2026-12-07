use std::ffi::CString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

pub fn find_in_path(bins: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for bin in bins {
            let candidate = dir.join(bin);
            if executable(&candidate) {
                return std::path::absolute(candidate).ok();
            }
        }
    }
    None
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn cache_dir(app: &str) -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from) {
        if xdg.is_absolute() {
            return Some(xdg.join(app));
        }
    }
    home_dir().map(|home| home.join(".cache").join(app))
}

/// Expand a leading `~` and make the path absolute against `$HOME`.
pub fn expand_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir().unwrap_or_else(|| PathBuf::from("/"));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    }
}

/// Display a local path without leaking the user's home directory.
pub fn display_path(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return "not set".into();
    }
    if let Some(home) = home_dir() {
        if let Ok(rest) = path.strip_prefix(&home) {
            if rest.as_os_str().is_empty() {
                return "~".into();
            }
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("sha256sum: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "sha256sum failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "sha256sum returned no digest".into())
}

pub fn sha256_text(text: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("sha256sum: {e}"))?;
    if let Some(stdin) = child.stdin.take() {
        let mut stdin = stdin;
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("sha256sum: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("sha256sum: {e}"))?;
    if !output.status.success() {
        return Err("sha256sum failed".into());
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "sha256sum returned no digest".into())
}

pub fn free_space_gib(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    let c_path = CString::new(probe.as_os_str().as_encoded_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    let result = unsafe { libc::statvfs(c_path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    let available = stats.f_bavail as u128 * stats.f_frsize as u128;
    Some((available / (1024 * 1024 * 1024)) as u64)
}

pub fn download(url: &str, destination: &Path, label: &str) -> Result<(), String> {
    if destination.is_file() && destination.metadata().map(|m| m.len()).unwrap_or(0) > 0 {
        return Ok(());
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let temporary = destination.with_extension(format!(
        "{}.part",
        destination
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("download")
    ));
    let _ = fs::remove_file(&temporary);
    let output = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--retry",
            "2",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(&temporary)
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot start curl for {label}: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&temporary);
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "download of {label} failed ({}): {}",
            output.status,
            detail.trim()
        ));
    }
    fs::rename(&temporary, destination)
        .map_err(|e| format!("cannot store {label} at {}: {e}", destination.display()))
}

pub fn proton_version(install: &Path) -> Option<(String, String)> {
    let version = fs::read_to_string(install.join("version")).ok()?;
    let mut fields = version.split_whitespace();
    let build = fields.next()?;
    let release = fields.next()?;
    (build.bytes().all(|byte| byte.is_ascii_digit()) && release.starts_with("GE-Proton"))
        .then(|| (build.to_owned(), release.to_owned()))
}

/// The `(major, minor)` of a `GE-Proton11-16` release label, when the label is a GE-Proton
/// build. Comparing the labels as text would order `11-9` *after* `11-16`.
pub fn ge_proton_version(label: &str) -> Option<(u32, u32)> {
    let rest = label.strip_prefix("GE-Proton")?;
    let mut parts = rest.split('-');
    let major = parts.next()?.parse().ok()?;
    let minor = parts
        .next()?
        .split(|character: char| !character.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    Some((major, minor))
}

/// Sort key for a GE-Proton install: the parsed release, not the folder name. An install
/// whose `version` file is missing or unparsable sorts first, so a usable build wins.
fn proton_sort_key(install: &Path) -> (u32, u32) {
    proton_version(install)
        .as_ref()
        .and_then(|(_, release)| ge_proton_version(release))
        .unwrap_or((0, 0))
}

/// Find the newest GE-Proton installed for Steam, then fall back to system Wine.
pub fn detect_wine(preferred: &str) -> (String, String) {
    if !preferred.trim().is_empty() {
        let path = expand_path(preferred);
        let label = wine_label(&path);
        return (path.to_string_lossy().into_owned(), label);
    }
    if let Some(home) = home_dir() {
        for base in [
            home.join(".local/share/Steam/compatibilitytools.d"),
            home.join(".steam/root/compatibilitytools.d"),
        ] {
            let Ok(entries) = fs::read_dir(&base) else {
                continue;
            };
            let mut candidates: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("GE-Proton"))
                        && executable(&path.join("files/bin/wine"))
                })
                .collect();
            candidates.sort_by_key(|path| proton_sort_key(path));
            if let Some(candidate) = candidates.pop() {
                let wine = candidate.join("files/bin/wine");
                let label = proton_version(&candidate)
                    .map(|(_, release)| release)
                    .unwrap_or_else(|| wine_label(&wine));
                return (wine.to_string_lossy().into_owned(), label);
            }
        }
    }
    match find_in_path(&["wine", "wine64"]) {
        Some(path) => {
            let label = wine_label(&path);
            (path.to_string_lossy().into_owned(), label)
        }
        None => (String::new(), "not found".into()),
    }
}

pub fn wine_label(path: &Path) -> String {
    if let Some(grandparent) = path.parent().and_then(Path::parent) {
        if let Some(install) = grandparent.parent() {
            if let Some((_, release)) = proton_version(install) {
                return release;
            }
        }
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("wine")
        .to_owned()
}

/// Find a helper beside the selected wine binary: wineserver, wine64, ...
pub fn sibling_wine_tool(wine: &str, name: &str) -> Option<PathBuf> {
    let path = Path::new(wine);
    let candidate = path.parent()?.join(name);
    executable(&candidate).then_some(candidate)
}

#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub exe: PathBuf,
    pub prefix: Option<PathBuf>,
}

/// Read the running processes whose comm matches, plus their WINEPREFIX.
pub fn processes_named(comm_name: &str) -> Vec<ProcessInfo> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let base = entry.path();
        let Ok(comm) = fs::read_to_string(base.join("comm")) else {
            continue;
        };
        if comm.trim() != comm_name {
            continue;
        }
        let exe = fs::read_link(base.join("exe")).unwrap_or_default();
        let prefix = fs::read(base.join("environ")).ok().and_then(|data| {
            data.split(|byte| *byte == 0)
                .find_map(|entry| entry.strip_prefix(b"WINEPREFIX="))
                .map(|value| PathBuf::from(String::from_utf8_lossy(value).into_owned()))
        });
        found.push(ProcessInfo { pid, exe, prefix });
    }
    found
}

pub fn same_path(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Keep wineserver/wine loader and PATH tied to the selected runtime. Without
/// this, a system wineserver can win the lookup and fail with a protocol
/// mismatch when GE-Proton is selected.
pub fn configure_wine_environment(command: &mut Command, wine: &str) {
    if wine.trim().is_empty() {
        return;
    }
    command.env("WINELOADER", wine);
    if let Some(server) = sibling_wine_tool(wine, "wineserver") {
        command.env("WINESERVER", server);
    }
    if let Some(directory) = Path::new(wine).parent() {
        let old_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![directory.to_path_buf()];
        paths.extend(std::env::split_paths(&old_path));
        if let Ok(value) = std::env::join_paths(paths) {
            command.env("PATH", value);
        }
    }
}

/// Open a package-manager command in the user's terminal so sudo can prompt there.
pub fn launch_terminal(command: &str) -> Result<(), String> {
    let script = format!(
        "{command}; status=$?; echo; read -r -p 'Command finished with status '\\''$status'\\''. Press Enter to close…' _"
    );
    let terminals: &[(&str, &[&str])] = &[
        ("$TERMINAL", &["-e", "bash", "-lc"]),
        ("x-terminal-emulator", &["-e", "bash", "-lc"]),
        ("konsole", &["-e", "bash", "-lc"]),
        ("gnome-terminal", &["--", "bash", "-lc"]),
        ("alacritty", &["-e", "bash", "-lc"]),
        ("kitty", &["bash", "-lc"]),
        ("wezterm", &["start", "--", "bash", "-lc"]),
        ("foot", &["bash", "-lc"]),
        ("xterm", &["-e", "bash", "-lc"]),
    ];
    for (program, args) in terminals {
        let program = if *program == "$TERMINAL" {
            match std::env::var("TERMINAL") {
                Ok(value) if !value.trim().is_empty() => value,
                _ => continue,
            }
        } else {
            (*program).to_owned()
        };
        let mut cmd = Command::new(&program);
        cmd.args(*args)
            .arg(&script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }
    Err(format!(
        "No terminal emulator found. Run this yourself:\n{command}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_paths_hide_the_home_directory() {
        let home = home_dir().unwrap();
        let shown = display_path(&home.join("Games/scarlett/ScarlettPort-Runtime.exe"));
        assert_eq!(shown, "~/Games/scarlett/ScarlettPort-Runtime.exe");
    }

    #[test]
    fn ge_proton_releases_parse_and_sort_by_number() {
        assert_eq!(ge_proton_version("GE-Proton11-16"), Some((11, 16)));
        assert_eq!(ge_proton_version("GE-Proton11-9"), Some((11, 9)));
        assert_eq!(ge_proton_version("GE-Proton10-25-x86_64"), Some((10, 25)));
        assert_eq!(ge_proton_version("wine-11.21 (Staging)"), None);
        assert_eq!(ge_proton_version("GE-Proton11"), None);

        // The folder-name ordering is what `detect_wine` used to rely on, and it picks the
        // older build here: `"11-9" > "11-16"` as text.
        assert!("GE-Proton11-9" > "GE-Proton11-16");
        assert!(ge_proton_version("GE-Proton11-9") < ge_proton_version("GE-Proton11-16"));
        assert!(ge_proton_version("GE-Proton11-16") < ge_proton_version("GE-Proton11-17"));
        assert!(ge_proton_version("GE-Proton10-25") < ge_proton_version("GE-Proton11-1"));
    }
}
