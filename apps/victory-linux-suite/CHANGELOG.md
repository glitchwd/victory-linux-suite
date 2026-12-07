# Changelog

All notable changes to `victory-linux-suite` are documented in this file. Format loosely
follows [Keep a Changelog](https://keepachangelog.com/); versions are semver.

## [Unreleased]

### Added

- **LARP fork support (`forks/larp.json`) & runtime fork registry**: `ForkSpec` descriptors can now be loaded and overridden at runtime from `~/.config/victory-linux-suite/forks/*.json` (and `<exe_dir>/forks/*.json`). LARP (`larp.exe run --execute`, `LARP_*` environment mapping, `LARP_NO_MODS` opt-out, `LARP_PRELOAD=1` prepare, and `LARP_PRELOAD_THREADS=low` / `LARP_PIPELINE_BLOBS=0` Wine defaults) is supported out of the box.
- **Expanded NVIDIA Linux shader disk cache defaults**: `apply_env` now sets `__GL_SHADER_DISK_CACHE=1`, `__GL_SHADER_DISK_CACHE_SIZE=10737418240` (10 GiB), and `__GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1` when unset, preventing shader eviction and repeated recompilations under Proton/vkd3d-proton.
- **Interactive `[Enter]` browse for `Game build` and missing layer** in the Environment tab.
- **Safe configuration reset** (`--reset-config`): a dry run prints exactly what would be
  removed — `config.json`, the saved setups in `profiles/`, a leftover agent progress
  file — and the deletion happens only with `--yes`. Wine prefixes, the ScarlettPort
  runtime, game folders, logs, saves and the download cache are never touched and are
  listed as kept.
- **Deploy preflight** (`--preflight [DIR]`): audits what would ship in a source archive
  and flags credentials and secrets, local configuration, private logs, unreviewed
  screenshots, Windows binaries and runtime payloads, Wine-prefix data, partial
  downloads and oversized files. Build outputs (`target/`, `dist/`) are excluded from
  the scan and reported as informational. It never deletes anything and exits non-zero
  while anything is flagged.
- **Agent session surface in the TUI**: agent progress shows on the notice line (white
  text, beside the normal warning) and in a compact `AGENT SESSION` panel on the
  Troubleshoot tab with phase, action in progress, outcome and next step. Updates
  expire after two minutes, the handoff directory must be `0700`, the file `0600`, and
  only allowlisted codes render — free text, paths and logs are dropped at parse time.

### Changed

- Capitalize the banner wordmark as **“glitchwd's VIctory Linux Suite”**.
- Shorten the README to a quick reference with a local-agent handoff prompt; keep setup and
  troubleshooting details in the documentation.
- Remove legacy project lineage from the README and compatibility notes.
- The agent handoff prompt now covers the troubleshooting workflow, progress reporting,
  and the rule that the agent never runs `--prepare`, installs packages or launches the
  game without the user's explicit approval for that step.
- Agent activity moved out of the session card in the banner (where the extra lines were
  clipped) into the notice line and the Troubleshoot panel.
- Documented why the suite ships no local MCP server: `--check`, `--reset-config` and the
  allowlisted progress file already cover agent needs with a smaller, local-only surface.

### Fixed

- The guard no longer reports **VKD3D-Proton not loaded** for every log line that merely
  mentions `vkd3d`. vkd3d-proton and the NVIDIA driver write their own allocation and feature
  errors with that prefix, and `WINEDEBUG=-fixme` does not silence them (it only affects
  Wine). The rule now requires real loader wording — `import_dll`, `c0000135`,
  `status_dll_not_found`, `failed to load`, `dll not found`, `unimplemented function`.
- Device-memory exhaustion is now reported as **GPU out of memory** — VRAM and the driver's
  pinned pages, which no swapfile can back — and the *add a 40 GiB swapfile* advice is
  reserved for host allocator failures (`std::bad_alloc`, host `out of memory`). Previously
  every `NV_ERR_NO_MEMORY` from the driver produced the swapfile recommendation.
- The **PATHS & RUNTIME** panel (`I`) describes the field the cursor is on and names the real
  browse key (`F2`); before, every field was told to browse for `ScarlettPort-Runtime.exe`,
  which is only true for the first one.

## [0.2.1] - 2026-12-01

### Changed

- Recommend **GE-Proton 11-16 or newer**: 11-15 first shipped the `wineserver` view tree but
  also introduced a dxbc-spirv shader miscompile (`#1044`) that 11-16 fixes. The **Wine
  view-tree (wineserver)** check now reads **WARN** for 11-15 instead of PASS.
- Repository renamed to **`victory-linux-suite`**; every self-reference (release link,
  GitHub Pages footer, `build-html.py`, `git clone` commands) updated.
- Docs clarified the "bring your own game" stance: the app ships no game or runtime, and the
  guides no longer name a specific pre-release build.
- Setup guide leads with **Fedora** (primary target), then Arch, Debian/Ubuntu and openSUSE.
- The banner, `--about`, the Cargo description and the first colour palette were de-branded
  (the palette is now `Sunset (Pink)`; the old `vice_city` config value still loads).
- The banner uses the **VICTORY** wordmark (`VI` in the theme palette, `CTORY` muted) with the
  VIctory Linux Suite credit underneath it. Screenshots and the walkthrough GIF were
  re-recorded from a neutral config.

## [0.2.0] - 2026-12-01

### Added

- **RAM + page file ≥ 52 GiB check** (`2` → *RAM + page file*): if it is below the
  threshold, `Enter` opens a terminal that creates a 40 GiB on-disk swapfile (btrfs-aware)
  and enables it. This fixes the Frame 0 crash with `NVRM NV_ERR_NO_MEMORY`. The TUI also
  shows a startup warning. zram does not count: the title needs real disk-backed swap.
- **DXVK DXGI (swapchain) check** (`2`): if the DXVK `dxgi.dll` is missing, `Enter`/`P`
  copies it from the selected build next to the runtime. Wine's built-in `dxgi` hits an
  access violation (`0xc0000005` in `libvkd3d-1.dll`) on this title's D3D12 swapchain;
  DXVK's does not. The runner adds `dxgi=n` to `WINEDLLOVERRIDES` when the native
  `dxgi.dll` is present.
- **DXC compiler (helpers) check** (`2`): looks for a 64-bit `dxcompiler.dll` on the PC
  and copies it (with `dxil.dll`) next to the runtime. Without DXC the two-plane composer
  is never built and the screen stays black even while frames are drawn. Added to
  `prepare_all`.
- **Wine view-tree (wineserver) check** (`2`): PASS on **GE-Proton 11-15** or newer
  (wineserver indexes views in a red-black tree, GE PR #1013); WARN on older runtimes,
  where the title maps/unmaps thousands of views per second in a list and the frame rate
  collapses to 0.1–1 fps with the window marked *"Is Not Responding"*.
- **GPU (adapter)** in `K` (`A`): forces the dedicated GPU on hybrid laptops
  (`SCARLETT_ADAPTER`); the config summary shows the GPU line.
- **`extra_env`** (config) and `--env NAME=VALUE`: extra environment variables for the
  runtime (`__VK_LAYER_NV_optimus`, `VKD3D_DISABLE_EXTENSIONS`, …).
- **Theme & logo FX (`T`)**: four colour palettes (Vice City, Cyber Neon, Bloodline, Stealth),
  three animations (Wave, Pulse, Static) and three speeds for the banner logo. The choice is
  saved in `config.json` (`palette`, `anim_mode`, `anim_speed`) and restored at the next
  start. Ported back from victory-px; see `src/theme.rs`.

### Fixed

- **Visible prepare progress**: `shaders`/`warm` now stream stdout and the progress lines
  land in Environment instead of making the TUI look frozen.
- **Process monitor under Wine**: the `comm` is `main`, not the exe; processes are matched
  by cmdline so the session shows RUNNING and `Ctrl+K` stops the right processes.
- **Session no longer ends early**: the monitor scanned every 500 ms and could miss a
  just-started `wine`, closing the session and killing the process after 0.3 s. The real
  child is now authoritative.
- **Dedicated GPU**: `VK_ICD_FILENAMES` is ignored inside Wine; `__VK_LAYER_NV_optimus` is
  used instead.

### Docs

- `ONBOARDING.md`: end-to-end path from a blank Linux machine to playing, including every
  recent fix.
- `TROUBLESHOOTING.md`: expanded symptom → cause → fix guide (swap, DXVK `dxgi`, DXC,
  wineserver view-tree, GPU adapter, VKD3D-Proton, DLSS / Frame Generation).
- `AUDIT.md`: ScarlettPort v0.6.0 audit and port feasibility study.

## [0.1.0] - 2026-11-30

Initial Linux suite integration for ScarlettPort.

- `ScarlettPort-Runtime.exe` runtime with the `play` subcommand (the runtime applies its
  own "Stable" switch set); switches exposed via `--set`; path kept in `KEPT`.
- Shader prepare with `shaders` + `warm` and a stamp.
- Dependency audit, verified fixes (VKD3D-Proton 3.1, d3dcompiler), loadout, runtime log.
- Removed unused legacy reports, theme, sparkline and diagnostics.
