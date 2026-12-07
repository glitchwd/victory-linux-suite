# glitchwd's VIctory Linux Suite

![VIctory Linux Suite in the terminal](screenshots/victory-linux-suite-tui.gif)

**Prepare, configure, launch, and monitor VIctory layers (ScarlettPort, Darner, LARP) on Linux with Wine/Proton.**

[Latest release](https://github.com/glitchwd/victory-linux-suite/releases/latest) · [Documentation](docs/index.html) · [GPL-3.0](LICENSE)

Bring your own game files and compatibility-layer runtime. The suite manages the Linux setup around them.

## Quick start

Download and extract the [Linux x86-64 release](https://github.com/glitchwd/victory-linux-suite/releases/latest), then run:

```sh
./victory-linux-suite
```

Or build from source:

```sh
cd apps/victory-linux-suite
cargo build --release --locked
./target/release/victory-linux-suite
```

## Keys

| Key | Action |
| --- | --- |
| `S` | Launch / stop |
| `P` | Prepare environment |
| `K` | Runtime settings |
| `B` | Saved setups |
| `I` | Paths and runtime |
| `G` | Gamescope |
| `1` / `2` / `3` | Monitor / environment / troubleshooting |
| `?` | Help |

## Reset and deploy preflight

Start over from a clean configuration without touching anything the suite does not own:

```sh
victory-linux-suite --reset-config          # dry run: prints exactly what would be removed
victory-linux-suite --reset-config --yes    # deletes the suite configuration only
```

The reset removes `config.json`, the saved setups in `profiles/` and a leftover agent
progress file — nothing else. Wine prefixes, the ScarlettPort runtime, game folders,
logs, saves and the download cache are never deleted; the dry run lists them as `keep`.

Before packaging or publishing the source, audit what would ship:

```sh
victory-linux-suite --preflight             # scan the current folder (defaults to `.`)
victory-linux-suite --preflight apps/victory-linux-suite
```

The scan covers every tracked file plus every untracked file that is not ignored —
exactly what a blanket `git add` would include — and flags credentials and secrets,
local configuration, logs, unreviewed screenshots, Windows binaries or runtime
payloads, Wine-prefix data, partial downloads and oversized files. Build outputs
(`target/`, `dist/`) are excluded from the scan and reported as informational. It never
deletes anything; it exits non-zero when something must be resolved first.

## Agent handoff

Copy this prompt into your local agent:

> You are troubleshooting the VIctory Linux Suite on this machine. Read
> `docs/ONBOARDING.md` and `docs/TROUBLESHOOTING.md` first. Run
> `victory-linux-suite --check` and summarize the failing checks before changing
> anything. Diagnose from the audit output and the Troubleshoot tab; propose one fix at
> a time. While the suite is open, report progress with the allowlisted status codes
> below. Never run `--prepare`, install system packages, or launch the game without the
> user's explicit approval for that exact step. Never put paths, user names, log lines
> or game data into progress updates. Remove the progress file when the task ends.

When the suite is open, report progress by writing JSON to
`$XDG_RUNTIME_DIR/victory-linux-suite/agent-progress.json` (or
`~/.cache/victory-linux-suite/agent-progress.json` if unset). Create the directory with
mode `0700` and the file with mode `0600`; update atomically by writing a temporary file
then renaming it. The TUI refuses to render anything else: a symlink, a file over 4 KiB,
a directory that is not `0700`, or an update older than two minutes is ignored, so a
dead agent cannot leave a stale status on screen. Use only these identifiers; the TUI
maps them to fixed labels and drops free text, paths, logs and unknown values:

```json
{"phase":"audit","doing":"check","result":"warning","next":"ask_game"}
```

Allowed `phase`: `audit`, `configure`, `prepare`, `launch`. Allowed `doing`: `read_docs`,
`check`, `set_game`, `set_runtime`, `prepare`, `launch`, `review`. Allowed `result`:
`ready`, `warning`, `blocked`, `done`. Allowed `next`: `ask_game`, `rerun_check`,
`prepare`, `report`. Remove the file when the task ends. The TUI polls every 500 ms:
progress appears on the notice line (white text) and in the compact `AGENT SESSION`
panel on the Troubleshoot tab, showing phase, current action, outcome and next step.

### Why there is no MCP server

The suite deliberately ships no local MCP server. Everything an agent needs already has
a narrow, auditable interface: `--check` (read-only audit), `--reset-config`, the TUI
itself, and the single allowlisted progress file above. An MCP layer would add a second
protocol surface — process supervision, tool permissions, transport — without any new
capability. Revisit this only for a concrete integration, and keep it offline with an
allowlisted tool set if you do.

## Requirements

Linux x86-64 · D3D12-capable Vulkan GPU · GE-Proton 11-16 or newer · your own ScarlettPort runtime and game files.

## Guides

- [Onboarding](docs/ONBOARDING.md) · [Setup](docs/SETUP.md) · [Troubleshooting](docs/TROUBLESHOOTING.md)
- [Runtime compatibility notes](docs/AUDIT.md)

## License

Copyright © 2026 glitchwd. Licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
