# Onboarding — from a blank Linux machine to playing

This is the guided path. It walks a machine that has **no Wine, no prefix, no
compatibility-layer runtime (Darner, ScarlettPort, or LARP)** all the way to a running
title, and it explains *why* each step exists so the same mistakes do not come back. For
the reference details see [SETUP.md](SETUP.md); when something goes wrong see
[TROUBLESHOOTING.md](TROUBLESHOOTING.md).

> `victory-linux-suite` ships **no** game files and **no** runtime. You provide your own
> Xbox Series dump and a supported compatibility-layer runtime. The TUI automates the rest:
> dependencies, verified downloads, prefix setup, and process supervision.

---

## 0. What you need

| | Requirement |
| --- | --- |
| OS | Linux x86-64, Wayland or X11, recent kernel |
| CPU | **AVX2** |
| RAM | 16 GB minimum, 32 GB recommended — and **RAM + page file ≥ 52 GiB** (see step 8) |
| GPU | D3D12-class GPU with working Vulkan and mesh shaders. Tested path: **NVIDIA RTX**; AMD/Intel run the Series S profile |
| Disk | SSD, several GiB free (shader cache + swapfile) |
| Runtime | **GE-Proton 11-16 or newer** (see step 3) |
| You bring | Your own Xbox Series game dump and a compatibility-layer runtime (step 5) |

Check the CPU flag:

```sh
grep -m1 -o avx2 /proc/cpuinfo
```

---

## 1. Get the launcher

**Pre-compiled binary (no toolchain needed).** Download the archive for Linux x86-64
from the [latest release](https://github.com/glitchwd/victory-linux-suite/releases/latest),
verify it against `SHA256SUMS`, and unpack:

```sh
tar -xzf victory-linux-suite-linux-amd64.tar.gz
./victory-linux-suite --version
```

**From source** (Rust stable):

```sh
git clone https://github.com/glitchwd/victory-linux-suite victory-linux-suite
cd victory-linux-suite/apps/victory-linux-suite
cargo build --release --locked
./target/release/victory-linux-suite
```

In development: `cargo run`, `cargo test`, `cargo clippy --all-targets -- -D warnings`.

---

## 2. System packages

The TUI audits these and, when one is missing, opens a terminal with the command for
*your* package manager (so `sudo` can prompt outside the TUI): `curl`, `tar`, `zstd`,
`unzip`, `sha256sum`, Wine/Proton, a Vulkan ICD, and optionally `gamescope`.

Install them up front — see [SETUP.md § 1](SETUP.md#1-system-packages) for the exact
commands per distro (Arch, Debian/Ubuntu, Fedora, openSUSE). Then confirm the GPU is
visible to Vulkan:

```sh
vulkaninfo --summary
```

If only `llvmpipe` shows up, Wine will software-render and the title is unplayable.

---

## 3. GE-Proton 11-16 or newer

ScarlettPort needs a current D3D12 → Vulkan translation, and — critically — a
`wineserver` that **indexes memory views in a tree**. GE-Proton **11-15** is the first
release with that fix (GE PR #1013, Wine bug 60868), but it also introduced a dxbc-spirv
shader miscompile: use **11-16 or newer**, which carries the fix. With older runtimes the
title maps/unmaps tens of thousands of views per second in a flat list and the frame rate
collapses to 0.1–1 fps with the window marked *"Is Not Responding"*.

Install from [GloriousEggroll/proton-ge-custom](https://github.com/GloriousEggroll/proton-ge-custom/releases)
into `~/.local/share/Steam/compatibilitytools.d/` (or `~/.steam/root/compatibilitytools.d/`).
`victory-linux-suite` picks the newest GE-Proton it finds. The **Wine view-tree (wineserver)**
check in `2` must read **PASS**; if it reads **WARN**, your runtime is too old.

---

## 4. Wine prefix

Resolution order: `--prefix`/`WINEPREFIX` → an existing `~/.wine` → a dedicated prefix at
`~/.local/share/victory-linux-suite/prefix`.

Prefer the dedicated prefix: it does not touch `~/.wine` and can be deleted on its own.
The TUI runs `wineboot -u` for you from the **Wine prefix** check (`Enter`) or during
**Prepare all** (`P`).

---

## 5. The ScarlettPort runtime

Download the `ScarlettPort-<version>-win64.zip` **only** from the official releases:

<https://github.com/ZigZagBoi1/ScarlettPort/releases>

Unpack it and verify the SHA-256 from the release notes. The zip contains
`ScarlettPort.exe` (the Windows launcher) and a `runtime/` folder with
`ScarlettPort-Runtime.exe` (the World engine) and the D3D12 Agility SDK DLLs. **On Linux
you use `runtime/ScarlettPort-Runtime.exe`** — the Windows launcher is not needed.

In the TUI press `O` to select `ScarlettPort-Runtime.exe`, or `I` to type the path, or use
`--runtime-dir` / `--runtime-exe`. If you point at `ScarlettPort.exe`, the TUI uses the
`ScarlettPort-Runtime.exe` under `runtime/`.

`victory-linux-suite` never downloads the runtime automatically: automating an unverified
executable is a risk that must stay manual.

---

## 6. Bring your own game

`victory-linux-suite` distributes nothing. You supply your own copy of the game — an Xbox Series
dump — and the TUI only points the runtime at it. Set, with `I`, the folder that holds the
dump, or the title's main `.exe` directly. The **Game build** check reports the resolved
path.

---

## 7. DLSS and Frame Generation (optional)

NVIDIA's licence does not allow redistributing Streamline. Download
`streamline-sdk-v2.14.16.zip` from <https://github.com/NVIDIA-RTX/Streamline/releases>,
unpack it, and set **Streamline dir** in `I` to the folder containing `sl.interposer.dll`
(or its `bin/x64`). A `streamline` folder next to `ScarlettPort-Runtime.exe` is also found
automatically. With Streamline present you can enable DLSS (`K` → `D`).

Frame Generation (`K` → `F`, type via `K` → `Y`):

| Your GPU | Frame generation |
| --- | --- |
| RTX 40 / 50 | Native **DLSS** frame generation |
| RTX 20 / 30 | No native DLSS FG (NVIDIA does not support it there). Use **FSR 3** — it needs DLSS upscaling on; the runtime downloads AMD's FidelityFX DLLs itself (`get-fsr`) |
| No DLSS | None — FSR 3 FG also needs DLSS upscaling on |

Frame Generation under Proton is experimental: hardware scheduling and fullscreen
behaviour vary. Expect to iterate.

---

## 8. Prepare (`P`)

In **Environment** press `P`. The TUI runs, in order:

| Step | What happens | Why it exists |
| --- | --- | --- |
| Wine prefix | `wineboot -u` in the chosen prefix | A clean, 64-bit prefix |
| Windows 10 mode | `HKCU\Software\Wine\Version = win10` | The title's D3D12 path expects Windows 10 |
| RAM + page file | Checks **RAM + page file ≥ 52 GiB**; `Enter` creates a 40 GiB swapfile | The title can commit ~48 GiB; without disk-backed swap the NVIDIA driver fails with `NV_ERR_NO_MEMORY` and the title closes at **Frame 0**. zram does **not** count |
| Wine vkd3d libraries | Copies `libvkd3d-*.dll` from the runtime into `system32`/`syswow64` | A prefix made by a different Wine build is missing them (`c0000135`) |
| VKD3D-Proton | Installs release `3.1`, SHA-256 of the archive, `d3d12.dll`+`d3d12core.dll` next to the runtime | D3D12 → Vulkan |
| DXVK DXGI (swapchain) | Copies DXVK's `dxgi.dll` from the selected build next to the runtime, then adds `dxgi=n` | Wine's built-in `dxgi` crashes on this title's D3D12 swapchain (`0xc0000005` in `libvkd3d-1.dll`) |
| DXC compiler (helpers) | Copies a 64-bit `dxcompiler.dll` (+ `dxil.dll`) next to the runtime | The runtime's two-plane composer and helpers are built with DXC; without it the screen is black while frames are drawn |
| D3DCompiler 47 | Copies `d3dcompiler_47.dll` from the runtime, if present | Some helpers need it |
| Shaders & pipelines | `ScarlettPort-Runtime.exe shaders <dump> --jobs N` + `warm --jobs N`, with a stamp | So the first launch does not compile every pipeline while you play |

The **Shaders & pipelines** step needs the game set and is slow (minutes) the first time
per runtime build and switch set. The stamp in `~/.local/state/victory-linux-suite/prepared.txt`
skips it when nothing changed.

---

## 9. Launch (`S`)

```sh
victory-linux-suite
# or, with a dedicated compositor + FSR:
victory-linux-suite --gamescope
```

Press `S` to launch and supervise. The TUI:

- runs `ScarlettPort-Runtime.exe play <game> [--series-s] --res … --dlss … --fps …` with
  the right `WINEPREFIX`, `WINEDLLPATH` and `WINEDLLOVERRIDES`;
- passes your `K` settings as `play` options or `--set NAME=VALUE`;
- follows `ScarlettPort-Runtime.exe` and the title;
- reads the runtime stdout and `SCARLETT_LOG_FILE`
  (`~/.local/state/victory-linux-suite/logs/layer.log`) and shows FPS, frame time, VRAM, RAM,
  GPU and preload progress.

`Ctrl+K` is the panic button: it kills the whole process group.

> If you skipped the shader prepare, the first launch compiles pipelines while you play:
> objects and faces are missing for about a minute per new scene. Do not interrupt it.

---

## 10. Controls

| Key | Action |
| --- | --- |
| `1` / `2` / `3` | Monitor · Environment · Troubleshoot |
| `S` | Start ScarlettPort, or stop the supervised session |
| `P` | Prepare everything automatable (includes shaders + warm) |
| `K` | ScarlettPort settings (console, resolution, DLSS, frame gen, fps, VRAM, …) |
| `B` | **Loadout**: saved setups — apply, create, delete |
| `Enter` | In Environment: run the selected fix. In Troubleshoot: open the linked check |
| `↑` / `↓` | Navigate checks, findings or log |
| `PgUp` / `PgDn`, `Home` / `End` | Scroll the log stream |
| `C` | Copy the whole log stream to the clipboard (including redacted paths) |
| `R` | Re-run the audit |
| `O` | Select `ScarlettPort-Runtime.exe` |
| `I` | Edit runtime, game, Wine, prefix and Streamline paths (`F2` opens a browser) |
| `G` | Gamescope and display |
| `F` | Log filter (ALL / WARN-ERR / METRICS) |
| `Ctrl+P` | Temporarily reveal redacted paths in the log |
| `Ctrl+K` | Panic button: kill ScarlettPort's process group |
| `L` / `D` | Open the log folder / the runtime folder |
| `?` | Help |
| `Q` / `Ctrl+C` | Stop the session and quit |

The **Monitor** tab does not capture the mouse pointer: you can select text and copy it
with `Ctrl+Shift+C`, or copy the whole log stream with `C`.

---

## 11. Diagnostics

```sh
victory-linux-suite --check                  # dependency audit; exit 1 if a hard requirement fails
victory-linux-suite --prepare                # run every automatic fix, then print the final audit
victory-linux-suite --run --duration 30      # headless launch, logs on stdout, 30 s
```

`--check` is what to paste into a bug report. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md)
for the symptom → cause → fix table.

---

## 12. Reset and uninstall

To start over from a clean configuration, use the built-in reset — it first prints
exactly what it would remove:

```sh
victory-linux-suite --reset-config          # dry run: list what would be removed
victory-linux-suite --reset-config --yes    # delete the suite configuration only
```

The reset removes only the suite's own configuration: `config.json`, the saved setups in
`profiles/` and a leftover agent progress file. Wine prefixes, the ScarlettPort runtime,
game folders, logs, saves and the download cache are never touched.

Manual removal, when you want it, is the same set of paths:

```sh
rm -f  ~/.config/victory-linux-suite/config.json   # TUI configuration
rm -rf ~/.config/victory-linux-suite/profiles      # saved setups
rm -rf ~/.local/share/victory-linux-suite/prefix   # the dedicated Wine prefix
rm -rf ~/.cache/victory-linux-suite                # downloaded, verified artifacts (re-fetched)
rm -rf ~/.local/state/victory-linux-suite          # controls, stamp, logs, reports
```

Never delete `~/.wine` if you use it for other Windows programs. The Wine prefix and
`ScarlettPort-Runtime.exe` stay where you put them.

---

## The fixes that got us here

Each row is a problem that cost real debugging time. The TUI now checks or fixes them
automatically; this is the map.

| Symptom | Root cause | Where it is handled |
| --- | --- | --- |
| Crash at **Frame 0**, `NVRM NV_ERR_NO_MEMORY` | RAM + page file below ~52 GiB; the title commits ~48 GiB | `2` → **RAM + page file**, swapfile helper (step 8) |
| `0xc0000005` in `libvkd3d-1.dll` after the first frame | Wine's built-in `dxgi` builds the D3D12 swapchain through `libvkd3d-1` | **DXVK DXGI (swapchain)** copies DXVK's `dxgi.dll`, adds `dxgi=n` |
| Frames drawn but the screen is black | The two-plane composer never built: Wine's HLSL compiler refuses the helper shaders and DXC is missing | **DXC compiler (helpers)** stages `dxcompiler.dll` + `dxil.dll` |
| 0.1–1 fps, *"Is Not Responding"* | Old `wineserver` keeps views in a list | **Wine view-tree (wineserver)** requires GE-Proton 11-16+ |
| Runs on the integrated GPU | Wine enumerates the iGPU first and the runtime picks the monitor's adapter | `K` → **GPU (adapter)** / `SCARLETT_ADAPTER` / `__VK_LAYER_NV_optimus` |
| `c0000135`, `import_dll libvkd3d-*` | Prefix made by a different Wine build | **Wine vkd3d libraries** |
| `VK_ERROR_DEVICE_LOST`, GPU `Xid` | VKD3D-Proton / driver; the raw-access-chain bug reads past 4 GiB | **VKD3D-Proton** + `VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains` |
| Missing heads/textures, wrong light | Some compute shaders do not become pipelines on the shipped VKD3D | vkd3d-proton master (CI `d3d12.dll`/`d3d12core.dll`) or Proton Experimental |
| The TUI looks frozen during prepare | Prepare stdout was not streamed | Visible prepare progress (0.2.0) |
| The session dies 0.3 s after launch | The monitor missed a just-started `wine` | The real child process is authoritative (0.2.0) |
