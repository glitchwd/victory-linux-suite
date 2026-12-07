---
name: scarlett-ai-troubleshoot
description: >-
  AI troubleshooting workflow for victory-linux-suite: streams live status to the TUI
  agent-progress banner, runs --check, inspects layer.log / darner-play-*.log / viper.log,
  diagnoses Wine/Proton/VKD3D/mod issues, and proposes or applies safe fixes.
---

# Scarlett Linux Suite — AI Troubleshooting Runbook

Use this skill when the user reports launch failures, crashes, black screens, missing mods, or runtime errors in `victory-linux-suite`.

## 1. Keep the TUI Progress Banner Updated

Always update `"${XDG_RUNTIME_DIR:-$HOME/.cache}/scarlett-linux-suite/agent-progress.json"` (TTL 120s) as you move through diagnosis:
1. Start audit: `{"phase":"audit","doing":"check","result":"warning","next":"rerun_check"}`
2. Inspecting/fixing config: `{"phase":"configure","doing":"review","result":"warning","next":"prepare"}`
3. Finished: `{"phase":"audit","doing":"review","result":"ready","next":"report"}`

## 2. Run Suite Diagnostics (Non-Destructive)

```sh
cd apps/victory-linux-suite
./target/release/scarlett-linux-suite --check
```
Inspect `~/.config/scarlett-linux-suite/config.json` (read-only first) to verify `fork`, `game_dir`, `layer_exe` / `darner_exe`, `allow_modded`, and `extra_env`.

## 3. Inspect Logs

- **Runtime log:**
  - ScarlettPort: check `layer.log` in the suite state logs directory.
  - Darner: check newest `darner-play-*.log` in the suite state logs directory.
- **Mod log:** check `<game_dir>/viper.log` if `allow_modded` is enabled.
- **Safety:** never delete Wine prefixes, saves, or game dumps; only report findings and apply safe suite-config or `--prepare` fixes with user confirmation.
