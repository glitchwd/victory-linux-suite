# Runtime compatibility notes

This page records the runtime contract used by victory-linux-suite and the checks needed before adding another compatible runtime.

## Supported runtimes (`forks/*.json`)

`victory-linux-suite` uses a `ForkSpec` registry (`forks/darner.json`, `forks/scarlett_port.json`, `forks/larp.json`, overridable in `~/.config/victory-linux-suite/forks/*.json`) to support multiple compatibility layers:

- **Darner** (`darner.exe`, `play` subcommand, `DARNER_*` env, in-game `F1` preload) — tested.
- **ScarlettPort** (`runtime/ScarlettPort-Runtime.exe` v0.6.0+, `play` / `shaders` / `warm` CLI, `SCARLETT_*` env) — tested.
- **LARP** (`larp.exe`, `run --execute`, `LARP_*` env, `LARP_PRELOAD=1` prepare) — experimental (`tested: false`).

The user supplies the runtime and game files.

## Compatibility contract

A candidate runtime can use a `ForkSpec` descriptor only if it preserves the relevant contract:

- runtime executable and launch command can be identified;
- launch and shader-prepare commands accept compatible arguments;
- environment variables, paths, and logs have compatible meanings;
- Wine/Proton can run the Windows executable on the target Linux setup.

A fork that differs in these areas needs its own `ForkSpec` adapter or capability flags. Similar naming or shared ancestry alone does not establish compatibility.

## Checks before adding a runtime

1. Record the runtime version and verify its supported command line.
2. Compare launch arguments, environment handling, path layout, and log output.
3. Check required Wine/Proton, VKD3D-Proton, driver, and helper-library versions.
4. Exercise shader preparation and a supervised launch on representative hardware.
5. Document unsupported features and per-runtime fixes before marking `"tested": true`.

## Implementation map

| Module | Responsibility |
| --- | --- |
| `src/suite.rs` | Fork registry (`ForkSpec`), runtime arguments, environment, prepare commands, and preparation stamp |
| `src/runner.rs` | Wine/Gamescope launch, process supervision, and log tailing |
| `src/checks.rs` | Dependency audit and verified fixes |
| `src/ui.rs` | Terminal interface and settings |
| `src/config.rs` | Preferences, XDG paths, and saved setups |
| `src/guard.rs`, `src/metrics.rs` | Log-driven diagnosis and runtime metrics |
| `src/ops.rs` | `--reset-config`, `--preflight`, and allowlisted agent progress |
