# Troubleshooting

First, always:

```sh
victory-linux-suite --check
```

The **3 → Troubleshoot** tab collects the failed checks and the log-driven rules. The
**2 → Environment** tab runs the fixes. `Ctrl+P` in **Monitor** temporarily reveals
redacted paths; `L` opens the layer log folder, `D` the ScarlettPort folder.

The table is ordered the way the failures usually appear: memory first, then the D3D12
stack, then the runtime, then the picture.

---

## Out of memory / crash at Frame 0 / `NV_ERR_NO_MEMORY`

The title commits up to **~48 GiB** and the engine requires **RAM + page file ≥ 52 GiB**.
When the host runs out, the NVIDIA driver logs
`NVRM: ... Out of memory [NV_ERR_NO_MEMORY] ... NV01_MEMORY_SYSTEM` and the title closes
at **Frame 0** with `BacktraceBreakpad` (the TUI shows *Layer exception*).

**zram does not count** — it is compressed RAM, not extra capacity. You need an
**on-disk swapfile (SSD)**. The TUI checks this: `2` → **RAM + page file** must read
`RAM + page file ≥ 52 GiB`; if it is yellow, `Enter` opens a terminal that creates a
40 GiB swapfile and enables it (it asks for `sudo` there). By hand:

```sh
# /home on btrfs (btrfs-progs >= 6.1):
sudo btrfs filesystem mkswapfile --size 40g /home/swapfile
sudo swapon /home/swapfile
# elsewhere (ext4/xfs):
sudo dd if=/dev/zero of=/home/swapfile bs=1M count=40960 status=progress
sudo chmod 600 /home/swapfile && sudo mkswap /home/swapfile && sudo swapon /home/swapfile
# make it permanent:
echo '/home/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab
```

Verify: `free -h` (the `Swap` line must exceed zram) and `swapon --show`. Close heavy
browsers/apps, and in the TUI use **Series S** (`K` → Space) with a low VRAM budget
(`K` → `V`).

If the crash **stays at Frame 0** after adding swap, memory is no longer the cause: go to
the next suspect (VKD3D-Proton), below.

---

## `Your wine binary was not upgraded correctly` / `wrong wineserver`

A `wineserver` from a *different* Wine build is active for that `WINEPREFIX` (usually the
system Wine still running, an old session, or a `wineserver` from the wrong `PATH`).

1. Close old windows/TUIs.
2. `2` → **Wine server** → `Enter`: the TUI kills only the wrong-build `wineserver`
   processes bound to that prefix.
3. Relaunch with `S`. The launcher sets `WINESERVER`, `WINELOADER` and prepends the
   selected runtime's directory to `PATH`.

By hand, with the same prefix:

```sh
WINEPREFIX="$HOME/.wine" wineserver -k
```

If it persists, check the processes:

```sh
pgrep -a wineserver
pgrep -af scarlett-port
```

---

## The layer exits with `c0000135` / `import_dll ... libvkd3d`

`c0000135` is `STATUS_DLL_NOT_FOUND`. If the prefix was created by a different Wine build
than the one selected (for example system Wine instead of GE-Proton), the
`libvkd3d-*.dll` that GE-Proton's `wined3d.dll`/`dxgi.dll` load are missing.

Fix: `2` → **Wine vkd3d libraries** → `Enter`, or `P`. The TUI copies the libraries from
the selected runtime into `system32`/`syswow64`.

---

## Frame rate collapses to 0.1–1 fps, window marked *"Is Not Responding"* — the wineserver view tree

Symptom: menus and setup screens run fast (tens/hundreds of fps), then when the heavy
content arrives (intro, world streaming) the frame rate falls to **0.1–1 fps**, the window
sits on a black frame and Wine marks it *"… Is Not Responding"*. In the log:

```text
0.1 fps, 9258.0 ms/frame
title views kept in the books alone (SCARLETT_SOFT_VIEWS) … 41584 such views now
```

The title keeps tens of thousands of 64 KiB views mapped and maps/unmaps about a thousand
per second. Proton's `wineserver` keeps them in a **list** and walks all of it on every
map/unmap while the client holds the memory lock, so every frame sinks. **GE-Proton 11-15**
(29 Nov) is the first release that indexes them in a **red-black tree** (GE PR #1013, Wine
bug 60868), but it also miscompiles dxbc-spirv shaders; **11-16** fixes that.

Fix: `2` → **Wine view-tree (wineserver)** must read **PASS**; if it reads **WARN** you are
on an older runtime. Install GE-Proton 11-16 or newer from
<https://github.com/GloriousEggroll/proton-ge-custom/releases>, unpack it into
`~/.local/share/Steam/compatibilitytools.d/` and select it in `I` → **Wine / Proton** (or
clear the field so the TUI picks the newest GE-Proton). In the Linux forks this patch takes
per-frame copies from 190–294 ms down to 22–25 ms and the world frame from seconds to tens
of milliseconds.

---

## `d3d12.dll` missing, VKD3D not loaded, or `VK_ERROR_DEVICE_LOST`

Fix:

1. `2` → **VKD3D-Proton** → `Enter`.
2. Check these exist next to `ScarlettPort-Runtime.exe`:

```text
ScarlettPort-Runtime.exe
d3d12.dll
d3d12core.dll
```

3. Update the GPU driver.
4. Verify the Vulkan ICD:

```sh
vulkaninfo --summary
```

ScarlettPort's `D3D12/` folder is for Microsoft's Windows runtime: under Wine the TUI
forces `d3d12,d3d12core=n`, so the VKD3D-Proton next to the runtime wins. If the runtime
still insists on the bundled one, rename the `D3D12` folder.

---

## Crash at the swapchain — `0xc0000005` in `libvkd3d-1.dll`

Symptom: after prepare the device is ready and a frame appears, then:

```text
ScarlettPort: unhandled exception 0xc0000005 at libvkd3d-1.dll+0x3fbd0 (read 0xffffffffffffffff)
  #0 libvkd3d-1.dll   #1 dxgi.dll   #2 dxgi.dll
```

This is **Wine's swapchain**: its built-in `dxgi.dll` builds the D3D12 swapchain through
`libvkd3d-1`, which hits an access violation. It is not Wayland: it happens identically on
Wayland, X11 and Gamescope.

**The fix is DXVK's `dxgi.dll` in place of the built-in one** (this is what VIctory's Linux
port, `BrayanOfficiel/VIctory-linux`, does). Automatic: in `2` → **DXVK DXGI (swapchain)**
press `Enter` (or let `P` do it). The TUI copies `dxgi.dll` from the selected build:

```text
<Proton>/files/lib/wine/dxvk/x86_64-windows/dxgi.dll  ->  <runtime>/dxgi.dll
```

and from then on `WINEDLLOVERRIDES` includes `dxgi=n`. With this done the title runs:
measured here, thousands of drawn frames (up to `frame=4096`, 38 912 draws in the window),
no exception.

By hand:

```sh
cp "<Proton>/files/lib/wine/dxvk/x86_64-windows/dxgi.dll" ~/Downloads/ScarlettPort/runtime/dxgi.dll
# and append  ;dxgi=n  to WINEDLLOVERRIDES (in extra_env or by hand)
```

Useful together:

- **vkd3d-proton master** instead of 3.1 (CI build): without it the crash slips earlier,
  at "Game Init".
- `VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains` (the read-past-4-GiB bug, #542).
- On NVIDIA do **not** set `VKD3D_CONFIG=no_descriptor_heap` (that is for AMD; on NVIDIA it
  makes every shader recompile).

---

## Black screen (it runs but nothing shows) — `dxcompiler.dll` (DXC)

Symptom: high FPS (hundreds) and everything black, and in the log:

```text
hlsl: compose (vs, vs_5_1): the system's HLSL compiler refused it (… no root signature); trying DXC
hlsl: compose (vs): DXC failed too (SCARLETT_DXC names dxcompiler.dll or its folder) error=Module not found. (0x8007007E)
host: two-plane composer not made; showing base plane only
```

The runtime builds its **two-plane composer** and other helpers with **DXC**; Wine's HLSL
compiler refuses them (no root signature) and without DXC the composer is never created →
black image even though frames are drawn.

Automatic fix: `2` → **DXC compiler (helpers)** → `Enter` (or `P`). The TUI finds a 64-bit
`dxcompiler.dll` on the PC (preferring a real one over Edge's) and copies it, with
`dxil.dll`, next to the runtime. By hand: copy `dxcompiler.dll` + `dxil.dll` next to
`ScarlettPort-Runtime.exe`, or point `SCARLETT_DXC` at the folder that has them.
`dxcompiler.dll` ships in the **Vulkan SDK**, in some game launchers, or in the
microsoft/DirectXShaderCompiler releases.

---

## GPU hang (`Xid 13/31/109`), frames that stop

ScarlettPort's Linux notes (`engine/docs/linux-proton.md`) report NVIDIA GPU hangs under
Proton, mitigated like this:

```sh
export VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains   # Xid 13/109
export VKD3D_CONFIG=no_descriptor_heap                    # Xid 31 in one cutscene
```

Pass them in the TUI environment (or with `--set` for the runtime switches) and retry. The
AMD/Intel path is not tested.

---

## Series S profile and shaders

If surfaces are missing (heads, textures) or the light is wrong, it is often not your
build: the fork's notes attribute some compute shaders that never become pipelines to
`vkd3d-proton` (Proton Experimental 3.2.0). Try **vkd3d-proton master** (`d3d12.dll`/
`d3d12core.dll` from its CI) next to the runtime, or Proton Experimental with `d3d12=n`.

---

## Pipelines refused / `shader model 6.6` / `CreatePipelineState` failed

The translator emits shaders the driver or the VKD3D build will not accept.

1. Update the GPU driver.
2. Reinstall VKD3D-Proton (`2` → **VKD3D-Proton**).
3. On AMD/Intel try the Series S profile (`K` → Console) and expect lower performance: the
   tested upstream path is NVIDIA RTX.

---

## `d3dcompiler_47.dll` missing

The layer loads `d3dcompiler_47.dll`. Fix: `2` → **D3DCompiler 47** → `Enter`. The TUI
copies it from the selected Wine runtime. If it is absent, Wine uses its built-in
(`d3dcompiler_47=n,b`) and the check stays a warning, not a blocker.

---

## DLSS not available / Streamline

NVIDIA does not allow redistributing Streamline. Download
`streamline-sdk-v2.14.16.zip` from <https://github.com/NVIDIA-RTX/Streamline/releases>,
unpack it, and set **Streamline dir** in `I` to the folder with `sl.interposer.dll` (or its
`bin/x64`). A `streamline` folder next to `ScarlettPort-Runtime.exe` is found automatically.
Then enable DLSS with `K` → `D`.

Frame Generation is less certain under Proton (hardware scheduling/fullscreen): it is
experimental. On **RTX 20/30** native DLSS Frame Generation is not supported by NVIDIA —
use **FSR 3** frame generation (it needs DLSS upscaling on; the runtime fetches AMD's
FidelityFX DLLs itself). On RTX 40/50 native DLSS Frame Generation is available.

---

## Runs on the wrong GPU (hybrid laptop, Intel + NVIDIA/AMD)

Symptom in the runtime log: `adapter=Mesa Intel(R) UHD Graphics …`. Wine enumerates the
integrated GPU first and the runtime picks "the monitor's card". Force the dedicated one in
`K` → **GPU (adapter)** (`A`), or set `SCARLETT_ADAPTER` (`NVIDIA` / `AMD` / part of the
name, or the index that appears in the startup log). Alternatively export it in the
environment before starting the TUI:

```sh
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/nvidia_icd.x86_64.json   # force the NVIDIA Vulkan
```

Note: `VK_ICD_FILENAMES` is ignored *inside* Wine; the launcher sets
`__VK_LAYER_NV_optimus` for that case.

---

## No ScarlettPort process detected

The TUI looks for processes with comm `ScarlettPort-Runtime.exe` (and the title's name) and
compares the cmdline with the configured path.

1. Check that `ScarlettPort-Runtime.exe` is the one chosen in `I`/`O`.
2. Open `L` and read the logs.
3. If it runs in another prefix, set the right one with `I` or `--prefix`.
4. If you started it outside the TUI, `S` can attach to the already-open process.

---

## The layer starts but the game does not

1. Check that your dump's main executable is in the folder chosen with `I`.
2. The TUI shows **Game build** with the resolved path.
3. Check the logs for shader, DLL or memory errors.

---

## The first launch looks stuck

The layer translates shaders and compiles pipelines. It can take a long time. Watch
**Monitor**: the `Preload // ...` line shows progress. Do not kill the process. Prepare
first with `P` (or `victory-linux-suite --prepare`) so the game starts immediately.

---

## Gamescope

If Gamescope is enabled but not installed:

```sh
# Fedora
sudo dnf install gamescope
# Arch
sudo pacman -S gamescope
# Debian / Ubuntu
sudo apt install gamescope
```

Or turn it off with `G`. Gamescope is optional: it gives a dedicated compositor and FSR, it
is not needed to run ScarlettPort.

---

## Wrong or corrupt prefix

Check:

```sh
ls "$WINEPREFIX/drive_c/windows"
test -f "$WINEPREFIX/system.reg" && echo ok
```

If the prefix is 32-bit or incomplete, recreate it. Use a dedicated prefix so you do not
destroy other Windows programs:

```sh
export WINEPREFIX="$HOME/.local/share/victory-linux-suite/prefix"
rm -rf "$WINEPREFIX"
WINEARCH=win64 wineboot -u
victory-linux-suite --prepare
```

Then reselect `ScarlettPort-Runtime.exe`.

---

## Download or hash errors

Downloads land in `~/.cache/victory-linux-suite/`. If a file is corrupt, the TUI rejects the
hash and installs nothing.

```sh
rm -rf ~/.cache/victory-linux-suite/vkd3d
```

Retry `P`. You need `curl`, `tar`, `zstd`, `unzip` and `sha256sum`.

---

## Local agent troubleshooting session

A local agent (Claude Code, Codex, a shell script) can troubleshoot alongside the TUI.
The workflow, encoded in the README handoff prompt:

1. Read the onboarding and this guide.
2. Run `victory-linux-suite --check` and read the audit output — that is the agent's
   view of the state; it never parses the TUI screen.
3. Propose fixes one at a time, and never run `--prepare`, install packages or launch
   the game without the user's explicit approval for that exact step.
4. While the suite is open, post progress (below) and remove the file when done.

Progress appears in two places: on the **notice line** at the bottom of the TUI (white
text, next to the normal warning) and in the **`AGENT SESSION`** panel on the
Troubleshoot tab, which shows the phase, the action in progress, the outcome and the
next step.

The channel is deliberately tight:

- Progress is a JSON file at `$XDG_RUNTIME_DIR/victory-linux-suite/agent-progress.json`
  (or `~/.cache/victory-linux-suite/agent-progress.json`), written atomically with mode
  `0600` inside a `0700` directory.
- Only allowlisted codes are accepted — `phase`: `audit`, `configure`, `prepare`,
  `launch`; `doing`: `read_docs`, `check`, `set_game`, `set_runtime`, `prepare`,
  `launch`, `review`; `result`: `ready`, `warning`, `blocked`, `done`; `next`:
  `ask_game`, `rerun_check`, `prepare`, `report`. Every code maps to a fixed label.
- Everything else is dropped before it can reach the screen: free text, paths, user
  names, log lines and game data cannot be displayed, even by accident.
- A symlink, a file over 4 KiB, a world-readable directory or an update older than two
  minutes is ignored — a dead agent cannot leave a stale status behind, and the suite
  never shows raw logs or paths from the channel.

There is no MCP server and no remote interface: the agent reads state through
`--check` and writes progress through the file. That keeps the surface local-only and
auditable.

---

## How to file a bug report

```sh
victory-linux-suite --check > scarlett-check.txt 2>&1
victory-linux-suite --run --duration 60 > scarlett-run.txt 2>&1
```

Attach:

- `scarlett-check.txt` and `scarlett-run.txt`;
- the runtime log (`~/.local/state/victory-linux-suite/logs/layer.log`, or `SCARLETT_LOG_FILE`);
- GPU, driver, Wine/Proton version, distro and kernel;
- ScarlettPort version and the SHA-256 of `ScarlettPort-Runtime.exe`.

Do not share personal paths or screenshots with sensitive data: the TUI logs redact paths,
but the runtime stdout may still contain them.
