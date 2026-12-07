# Setup from scratch

This guide covers a Linux machine with no Wine, no prefix and no compatibility-layer runtime (Darner, ScarlettPort, or LARP).
`victory-linux-suite` automates everything that can be downloaded and verified; system packages
stay with your distro's package manager because they need `sudo`.

## 1. System packages

The TUI checks: `curl`, `tar`, `zstd`, `unzip`, `sha256sum`, Wine/Proton, a Vulkan ICD and
`gamescope` (optional). **Fedora is the primary target** this launcher is developed and
tested on; the other distros work the same through their package manager.

### Fedora (primary target)

Enable [RPM Fusion](https://rpmfusion.org/Configuration) first if you want the NVIDIA driver.

```sh
sudo dnf install curl tar zstd unzip coreutils wine vulkan-loader vulkan-tools
# NVIDIA (RPM Fusion)
sudo dnf install akmod-nvidia
# AMD / Intel
sudo dnf install mesa-vulkan-drivers
# optional
sudo dnf install gamescope
```

### Arch Linux / Manjaro

```sh
sudo pacman -S --needed base-devel curl tar zstd unzip coreutils wine wine-mono wine-gecko \
  vulkan-icd-loader vulkan-tools
# NVIDIA
sudo pacman -S --needed nvidia-utils
# AMD
sudo pacman -S --needed vulkan-radeon lib32-vulkan-radeon
# optional
sudo pacman -S --needed gamescope
```

### Debian / Ubuntu / Linux Mint / Pop!_OS

```sh
sudo apt update
sudo apt install curl tar zstd unzip coreutils wine64 wine32 \
  libvulkan1 vulkan-tools
# NVIDIA: use your distro's proprietary driver
sudo apt install nvidia-driver
# AMD / Intel
sudo apt install mesa-vulkan-drivers
# optional
sudo apt install gamescope
```

### openSUSE

```sh
sudo zypper install curl tar zstd unzip coreutils wine vulkan-loader vulkan-tools
# NVIDIA
sudo zypper install nvidia-video-G06
# AMD / Intel
sudo zypper install Mesa-vulkan-drivers
# optional
sudo zypper install gamescope
```

Verify the Vulkan driver:

```sh
vulkaninfo --summary
```

Your GPU must appear. If only `llvmpipe` shows up, Wine will software-render and ScarlettPort
will be unplayable.

## 2. GE-Proton recommended

ScarlettPort needs an up-to-date D3D12 → Vulkan translation. `victory-linux-suite` automatically
uses the newest GE-Proton it finds in:

```text
~/.local/share/Steam/compatibilitytools.d/
~/.steam/root/compatibilitytools.d/
```

Install GE-Proton from the
[GloriousEggroll/proton-ge-custom](https://github.com/GloriousEggroll/proton-ge-custom/releases)
releases, unpacking the archive into the `compatibilitytools.d` folder. System Wine also
works, but it is the least tested path.

To force a runtime:

```sh
victory-linux-suite --wine /path/to/GE-Proton/files/bin/wine
# or
VICTORY_LINUX_SUITE_WINE=/path/to/wine victory-linux-suite
```

## 3. Wine prefix

Resolution order:

1. `--prefix` or `WINEPREFIX`, if set;
2. `~/.wine`, if an initialized prefix already exists;
3. a dedicated prefix at `~/.local/share/victory-linux-suite/prefix`.

The dedicated prefix is the recommended choice for a clean install: it does not touch your
`~/.wine` and can be deleted without losing other Windows programs.

If you want to create one explicitly:

```sh
export WINEPREFIX="$HOME/.local/share/victory-linux-suite/prefix"
WINEARCH=win64 wineboot -u
```

`victory-linux-suite` runs `wineboot -u` for you from the **Wine prefix** check (`Enter`) or with
`P`.

## 4. ScarlettPort (the runtime)

Download the `ScarlettPort-<version>-win64.zip` **only** from the official releases:

<https://github.com/ZigZagBoi1/ScarlettPort/releases>

Unpack it and verify the SHA-256 given in the release notes. It contains `ScarlettPort.exe`
(the Windows launcher) and a `runtime/` folder with `ScarlettPort-Runtime.exe` (the World
engine) and the D3D12 Agility SDK DLLs. **On Linux you use
`runtime/ScarlettPort-Runtime.exe`**: `ScarlettPort.exe` is the launcher and is not needed.

Then, in the TUI:

- `O` to select `ScarlettPort-Runtime.exe`;
- or `I` to type the path;
- or use `--runtime-dir` / `--runtime-exe`.

`victory-linux-suite` never downloads the runtime automatically: an unverified executable is a
risk that must not be automated. If you point at `ScarlettPort.exe`, the TUI uses the
`ScarlettPort-Runtime.exe` under `runtime/`.

## 5. Bring your own game

`victory-linux-suite` ships no game files. Supply your own Xbox Series dump and point the TUI at
it with `I`: either the folder that holds the dump or the title's main `.exe`. The
**Game build** check reports the resolved path.

## 6. DLSS (optional)

NVIDIA's licence does not allow redistributing Streamline. Download
`streamline-sdk-v2.14.16.zip` from:

<https://github.com/NVIDIA-RTX/Streamline/releases>

Unpack it and, in `I`, set **Streamline dir** to the folder that contains
`sl.interposer.dll` (or its `bin/x64`). Alternatively put a `streamline` folder next to
`ScarlettPort-Runtime.exe`: the TUI finds it by itself. With Streamline present you can
enable DLSS (`K` → `D`) and Frame Generation (`K` → `F`, RTX 40+).

## 7. Automatic preparation

In the **Environment** tab press `P`. The order is:

| Step | What happens |
| --- | --- |
| Wine prefix | `wineboot -u` in the chosen prefix |
| Windows 10 mode | `HKCU\Software\Wine\Version = win10` |
| Wine vkd3d libraries | copies `libvkd3d-*.dll` from the selected runtime into `system32`/`syswow64` |
| VKD3D-Proton | release `3.1`, archive SHA-256, `d3d12.dll`+`d3d12core.dll` next to `ScarlettPort-Runtime.exe` |
| DXVK DXGI (swapchain) | copies DXVK's `dxgi.dll` from the selected build next to the runtime |
| DXC compiler (helpers) | copies a 64-bit `dxcompiler.dll` (+ `dxil.dll`) next to the runtime |
| D3DCompiler 47 | copies `d3dcompiler_47.dll` from the runtime, if available |
| Shaders & pipelines | `ScarlettPort-Runtime.exe shaders <dump> --jobs N` + `ScarlettPort-Runtime.exe warm --jobs N`, with a stamp |

The **Shaders & pipelines** step needs the game to be set. It is slow (minutes) the first
time for each runtime build and switch set; the stamp in
`~/.local/state/victory-linux-suite/prepared.txt` avoids repeating it when nothing changes.

## 8. Launch

```sh
victory-linux-suite
# or
victory-linux-suite --gamescope
```

The TUI:

- runs `ScarlettPort-Runtime.exe play <game> [--series-s] --res … --dlss … --fps …` with the
  right `WINEPREFIX`, `WINEDLLPATH` and `WINEDLLOVERRIDES`;
- passes the `K` settings as `play` options or `--set NAME=VALUE`;
- follows `ScarlettPort-Runtime.exe` and the title;
- reads the runtime stdout and the `SCARLETT_LOG_FILE`
  (`~/.local/state/victory-linux-suite/logs/layer.log`) and shows FPS, frame time, VRAM, RAM, GPU
  and preload progress.

If you have not prepared the shaders, the first launch compiles pipelines while you play:
objects and faces are missing for about a minute per new scene. Do not interrupt it.

## 9. Verification and diagnostics

```sh
victory-linux-suite --check
victory-linux-suite --prepare
victory-linux-suite --run --duration 30
```

`--check` exits with code 1 if a mandatory requirement fails. Useful in CI or for a bug
report.

## 10. Reset

To start over from a clean configuration, use the built-in reset — the dry run first
prints exactly what would be removed, and the deletion is limited to the suite's own
configuration:

```sh
victory-linux-suite --reset-config          # dry run: list what would be removed
victory-linux-suite --reset-config --yes    # delete the suite configuration only
```

The reset removes `config.json`, the saved setups in `profiles/` and a leftover agent
progress file. Wine prefixes, the ScarlettPort runtime, game folders, logs, saves and
the download cache are never deleted; the dry run lists them as `keep`.

Only the dedicated prefix (manual):

```sh
rm -rf ~/.local/share/victory-linux-suite/prefix
```

Only the download cache (they will be re-downloaded and verified):

```sh
rm -rf ~/.cache/victory-linux-suite
```

Only the TUI state (controls, stamp, reports):

```sh
rm -rf ~/.local/state/victory-linux-suite
```

Only the TUI configuration (manual):

```sh
rm -f ~/.config/victory-linux-suite/config.json
```

Do not delete `~/.wine` if you use it for other Windows programs.

## 11. Uninstall

```sh
cargo uninstall victory-linux-suite   # if installed with cargo install
rm -rf ~/.config/victory-linux-suite ~/.local/state/victory-linux-suite ~/.local/share/victory-linux-suite
rm -rf ~/.cache/victory-linux-suite
```

The Wine prefix and `ScarlettPort-Runtime.exe` stay where you put them: remove them only if
you do not need them.

## 12. Deploy preflight

Before packaging or publishing the source — a release tarball, a repository push, a
patch — audit what would actually ship:

```sh
victory-linux-suite --preflight             # scan the current folder
victory-linux-suite --preflight path/to/tree
```

The scan covers every git-tracked file plus every untracked file that is not ignored —
exactly what a blanket `git add` would include — and flags:

| Severity | What it reports |
| --- | --- |
| `BLOCK` | credentials and secrets (`.env`, `.pem`, `.key`, `id_rsa`, `*credential*`, `*password*`, `*secret*`), Windows binaries and runtime payloads (`*.exe`, `*.dll`, `*.msi`, `ScarlettPort-Runtime*`), Wine-prefix data (`system.reg`, `drive_c/`), tracked logs, oversized content (> 50 MiB) |
| `WARN` | untracked files of any kind, local configuration (`config.json`, `*.local`), private logs, unreviewed screenshots, partial downloads (`*.part`), large files (> 10 MiB) |
| `INFO` | build artifacts on disk (`target/`, `dist/`) and their `.gitignore` coverage, pending deletions |

Build outputs, `.git/` and `node_modules/` are excluded from the scan and only reported
as reminders: they must never be packaged, but they are not part of the archive. The
preflight **never deletes anything** — it exits non-zero while any `BLOCK` or `WARN`
finding is present, and the fix is always yours to make (delete, ignore, or stage
deliberately).
