# victory-linux-suite contract

This repository is a **suite**: a container with a single app inside. It is not the Cargo
project. If you are about to run `cargo`, `cargo test` or `cargo build` from the root, you are
in the wrong place: move to `apps/victory-linux-suite`.

## Where things are

| Path | What it is |
| --- | --- |
| `apps/victory-linux-suite/` | **The application.** The `victory-linux-suite` Rust project, its `docs/`, `Cargo.toml`, `README.md` and `LICENSE`. This is where you work. |
| `apps/victory-linux-suite/src/` | The TUI source. |
| `apps/victory-linux-suite/docs/` | Product documentation: onboarding, troubleshooting, setup, audit + the HTML pages for GitHub Pages. |
| `.github/workflows/` | CI and release. GitHub reads workflows **only** from the repository root: they stay here and every job enters `apps/victory-linux-suite` with `working-directory`. |

## How to resume from this folder

```sh
cd apps/victory-linux-suite

cargo build --release --locked          # release build
./target/release/victory-linux-suite    # start the TUI
cargo test                              # tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check
```

Audit and diagnostics (the TUI is not needed):

```sh
./target/release/victory-linux-suite --check              # dependency audit, exit 1 if a requirement fails
./target/release/victory-linux-suite --prepare            # automatic fixes + final audit
./target/release/victory-linux-suite --run --duration 30  # headless launch for 30 s
```

## Rules

- Do **not** create a second `Cargo.toml` in the repository root.
- Do **not** move `.github/` into the app: the workflows would stop being read.
- The product version lives in `apps/victory-linux-suite/Cargo.toml` (`version`) and must be kept in
  step with `apps/victory-linux-suite/CHANGELOG.md`.
- A release publishes the **pre-compiled** Rust binary
  (`victory-linux-suite-linux-amd64.tar.gz` + `SHA256SUMS`) from the GitHub release. See
  `.github/workflows/release.yml`.
- Product documentation is in **English** (onboarding, troubleshooting, HTML). Internal notes
  and this file may stay in another language, but nothing user-facing may be non-English.
- Never commit: the game dump, `darner.exe` / `ScarlettPort-Runtime.exe` runtimes, NVIDIA/AMD files,
  Wine prefixes, caches or builds (`target/`, `dist/`).

## What the app is (in two lines)

`victory-linux-suite` is a Rust TUI that prepares, launches, monitors and diagnoses
**VIctory** compatibility layers (**Darner** and **ScarlettPort**) on
Linux through Wine/Proton. It distributes neither the game nor the runtime: the user brings
their own files and the TUI automates dependencies, fixes and supervision. See
[`apps/victory-linux-suite/README.md`](apps/victory-linux-suite/README.md) and
[`apps/victory-linux-suite/docs/ONBOARDING.md`](apps/victory-linux-suite/docs/ONBOARDING.md).
