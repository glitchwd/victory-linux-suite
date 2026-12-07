---
name: scarlett-fork-setup
description: >-
  Configure, verify, and switch compatibility-layer forks (ScarlettPort and Darner)
  in scarlett-linux-suite. Use when the user asks to set up, configure, add, or
  troubleshoot a fork, runtime executable, or Proton/Wine launch in this repository.
---

# Scarlett Linux Suite — Fork Setup & Verification

Use this runbook whenever configuring or debugging a fork (`ScarlettPort` or `Darner`) in `scarlett-linux-suite`.

## 1. Verify the Fork Binary on Disk First

Never assume a fork executable exists at a guessed path. Always check disk first:

```sh
find ~/Downloads ~/Games -maxdepth 4 \( -iname "darner.exe" -o -iname "ScarlettPort-Runtime.exe" -o -iname "scarlett.exe" \) 2>/dev/null
```

- **ScarlettPort**: expects `ScarlettPort-Runtime.exe` (inside `runtime/` of the unpacked release). `ScarlettPort.exe` is the Windows launcher and is redirected to `runtime/ScarlettPort-Runtime.exe`.
- **Darner**: expects `darner.exe` placed in the same folder as `game_scarlett_master.exe` (Xbox Series build `v1.0.2.1`).
- If the requested fork's `.exe` is **not** on disk, do **not** fabricate a path in `config.json`. Tell the user it is missing and point them to the official release instructions (`https://github.com/ZigZagBoi1/ScarlettPort/releases` for ScarlettPort, `https://darner.app/install/` for Darner, with SHA-256 verification).

## 2. Configure the Fork in `scarlett-linux-suite`

Configuration lives in `~/.config/scarlett-linux-suite/config.json`:
- `fork`: `"scarlett_port"` or `"darner"`
- `layer_exe`: path to `ScarlettPort-Runtime.exe`
- `darner_exe`: path to `darner.exe`
- `game_dir`: path to the dump folder containing `game_scarlett_master.exe`

You can configure a fork either:
1. Via CLI from `apps/scarlett-linux-suite`:
   ```sh
   ./target/release/scarlett-linux-suite --scarlett-exe /path/to/darner.exe --check
   ```
   (`--scarlett-exe` auto-detects `Fork::Darner` vs `Fork::ScarlettPort` from the filename and persists both `fork` and the fork-specific exe path.)
2. Or directly in `~/.config/scarlett-linux-suite/config.json` (preserving the other fork's path so `[F]` Fork Select can switch between them cleanly).

## 3. Audit & Prepare Before Launching

From `apps/scarlett-linux-suite`:

```sh
./target/release/scarlett-linux-suite --check
```

Confirm:
- **Layer check** is `PASS` for the active fork.
- **GE-Proton >= 11-16** is selected (required for the `wineserver` memory-view tree fix + `dxbc-spirv` fix).
- **RAM + swap >= 52 GiB** (to avoid commit-limit / `1455` crashes at world load).
- **VKD3D-Proton** and **DXVK `dxgi.dll`** are staged beside the active runtime if needed.

## 4. Fork-Specific Behavior & Caveats

- **ScarlettPort**: uses `play <game> --series-s ...`, `shaders`, and `warm` CLI subcommands (`--prepare` runs shader translation + pipeline warm-up).
- **Darner**:
  - Has **no** `play` / `shaders` / `warm` CLI subcommands (`--prepare` is a no-op; shaders preload in-game via `F1 -> Tools -> Preload shaders`).
  - Configured in-game via `F1` (`F2` memory advisor, `F3` stats) and `DARNER_*` env vars (`DARNER_NATIVE_MOUSE`, `DARNER_PROMPTS`).
  - Logs live in `<WINEPREFIX>/drive_c/users/steamuser/AppData/Local/darner/logs/darner-play-*.log`.
  - **Linux/Proton caveats**: keep **Ray Tracing = OFF** (`0x887A0006` device hang) and **Frame Generation = OFF** (Streamline `setDynamicMFGParams failed` VRAM leak under Proton, `darner.app/issues/` #111).

## 5. User Selection in TUI

Once configured, the user switches forks directly in the TUI with **`[F]`** (**FORK SELECT**):
- `[↑/↓]` + `[Enter]` activates `ScarlettPort` or `Darner` (showing `READY` when the `.exe` exists).
- `[O]` inside `[F]` browses for the highlighted fork's `.exe`.
