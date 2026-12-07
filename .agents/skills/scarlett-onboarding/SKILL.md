---
name: scarlett-onboarding
description: >-
  Guided first-time setup of victory-linux-suite / scarlett-linux-suite: locates
  game_scarlett_master.exe (1.0.2.1), configures runtime fork (ScarlettPort or Darner),
  runs --check / --prepare, and streams live status to the TUI agent-progress banner.
---

# Scarlett Linux Suite — Initial Onboarding & Setup

Use this skill when a user has just downloaded `victory-linux-suite` (`scarlett-linux-suite`) and wants an AI agent to configure the environment end-to-end.

## 1. Stream Live Progress to the TUI

Before running commands, create or update the progress file (max 4096 bytes, private dir `0700`) so the TUI displays live agent activity:
- Path: `"$XDG_RUNTIME_DIR/scarlett-linux-suite/agent-progress.json"` (fallback `"$HOME/.cache/scarlett-linux-suite/agent-progress.json"`).
- Allowed codes only:
  - `phase`: `"audit"` | `"configure"` | `"prepare"` | `"launch"`
  - `doing`: `"read_docs"` | `"check"` | `"set_game"` | `"set_runtime"` | `"prepare"` | `"launch"` | `"review"`
  - `result`: `"ready"` | `"warning"` | `"blocked"` | `"done"`
  - `next`: `"ask_game"` | `"rerun_check"` | `"prepare"` | `"report"`

Example update:
```sh
mkdir -p "${XDG_RUNTIME_DIR:-$HOME/.cache}/scarlett-linux-suite"
chmod 700 "${XDG_RUNTIME_DIR:-$HOME/.cache}/scarlett-linux-suite"
printf '{"phase":"audit","doing":"check","result":"done","next":"prepare"}\n' \
  > "${XDG_RUNTIME_DIR:-$HOME/.cache}/scarlett-linux-suite/agent-progress.json"
```

## 2. Discover Game Dump & Runtime on Disk

Never invent paths. Locate existing files first:
```sh
find ~/Downloads ~/Games -maxdepth 4 \( -iname "game_scarlett_master.exe" -o -iname "darner.exe" -o -iname "ScarlettPort-Runtime.exe" \) 2>/dev/null
```
- If `game_scarlett_master.exe` is missing, set `"result":"blocked","next":"ask_game"` and ask the user for their legal dump path.

## 3. Configure & Audit

From `apps/victory-linux-suite` (or using the release binary):
1. Update progress to `{"phase":"configure","doing":"set_runtime","result":"done","next":"rerun_check"}`.
2. Run `--check`:
   ```sh
   ./target/release/scarlett-linux-suite --check
   ```
3. If dependencies/prefix items need automated setup, update progress to `{"phase":"prepare","doing":"prepare","result":"warning","next":"prepare"}` and run `--prepare`:
   ```sh
   ./target/release/scarlett-linux-suite --prepare
   ```
4. Re-run `--check` and finish with `{"phase":"audit","doing":"review","result":"ready","next":"report"}`.
