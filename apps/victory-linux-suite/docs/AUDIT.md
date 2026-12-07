# Runtime compatibility notes

This page records the runtime contract used by victory-linux-suite and the checks needed before adding another compatible runtime.

## Current reference runtime

The current reference is ScarlettPort **v0.6.0**. Its Windows runtime, `runtime/ScarlettPort-Runtime.exe`, runs under Wine/Proton on Linux; the Windows launcher is not required. The user supplies the runtime and game files.

The suite uses the runtime's `play` subcommand and configures it with explicit arguments and `--set NAME=VALUE` switches. It runs `shaders` and `warm` separately when preparing shaders and pipelines.

## Compatibility contract

A candidate runtime can use the existing integration only if it preserves the relevant contract:

- runtime executable and launch command can be identified;
- `play`, `shaders`, and `warm` accept compatible arguments;
- environment variables, paths, and logs have compatible meanings;
- Wine/Proton can run the Windows executable on the target Linux setup.

A fork that differs in these areas needs its own adapter and capability map. Similar naming or shared ancestry alone does not establish compatibility.

## Checks before adding a runtime

1. Record the runtime version and verify its supported command line.
2. Compare launch arguments, environment handling, path layout, and log output.
3. Check required Wine/Proton, VKD3D-Proton, driver, and helper-library versions.
4. Exercise shader preparation and a supervised launch on representative hardware.
5. Document unsupported features and per-runtime fixes before making it selectable by default.

## Implementation map

| Module | Responsibility |
| --- | --- |
| `src/scarlett.rs` | Runtime arguments, environment, prepare commands, and preparation stamp |
| `src/runner.rs` | Wine/Gamescope launch, process supervision, and log tailing |
| `src/checks.rs` | Dependency audit and verified fixes |
| `src/ui.rs` | Terminal interface and settings |
| `src/config.rs` | Preferences, XDG paths, and saved setups |
| `src/guard.rs`, `src/metrics.rs` | Log-driven diagnosis and runtime metrics |

A future multi-runtime design should keep runtime detection, command construction, environment mapping, and advertised capabilities behind a per-runtime adapter. That lets the suite add compatible forks without exposing fork-specific assumptions in the common UI.
