---
name: scarlett-viper-mods
description: >-
  Check, install, patch, and troubleshoot VIper mods in victory-linux-suite: verifies
  viper-patch availability, inspects <game_dir>/mods/*.dll, checks viper.toml hotkey
  conflicts, patches game_scarlett_master.viper, and audits viper.log.
---

# Scarlett Linux Suite — VIper Mods Setup & Verification

Use this skill when the user wants to enable, add, or debug VIper `.dll` mods (`vi_test_suite.dll`, `vi_rayscreen.dll`, `vi_phone_browser.dll`, etc.) inside `victory-linux-suite`.

## 1. Check `viper-patch` Availability

Verify `viper-patch` is installed and executable:
```sh
which viper-patch || ls -la ~/.local/bin/viper-patch
```
If missing, inform the user that `viper-patch` is required in `~/.local/bin/viper-patch` (or `PATH`) to link `.dll` mods into `game_scarlett_master.viper`.

## 2. Inspect `<game_dir>/mods/` & Configs

1. Read `~/.config/scarlett-linux-suite/config.json` to find `game_dir`, `fork`, `allow_modded`, and `viper_mods`.
2. List available mod DLLs:
   ```sh
   ls -lh "<game_dir>/mods/"
   ```
3. **Check `viper.toml` hotkey overrides:**
   - Global `<game_dir>/viper.toml` `[keys]` overrides hotkeys for **all** mods.
   - If a global `menu = F4` is set in `<game_dir>/viper.toml`, it will override `vi_test_suite`'s `F10` menu! Move mod-specific hotkeys into `<game_dir>/mods/<mod_name>.toml` instead.

## 3. Patch & Verify Fork Mod Support

- `victory-linux-suite` generates `<game_dir>/game_scarlett_master.viper` from `game_scarlett_master.exe` using `viper-patch --mod <dll>`.
- Check fork environment support:
  - **ScarlettPort:** uses `SCARLETT_ALLOW_MODDED=1` and `play <game_scarlett_master.viper>`.
  - **Darner:** uses `DARNER_ALLOW_MODDED=1` and `play <game_scarlett_master.viper>` when `allow_modded` is `true` (defined in `forks/darner.json`).

## 4. Verify Mod Loading in `viper.log`

After a game launch, inspect `<game_dir>/viper.log`:
- Confirm `VIper ... running <mod> (mod X of Y)` appears.
- Confirm `action ...` bindings match expected keys and no `no action has that name` warnings appear from stale `viper.toml` entries.
