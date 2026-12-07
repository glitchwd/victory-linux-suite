# victory-linux-suite

Suite for **victory-linux-suite**, the Rust TUI console that prepares, launches, monitors, and
diagnoses VIctory layers (**Darner** and **ScarlettPort**) on Linux
(Wine / Proton / Gamescope). It is an **educational tool**: bring your own game and runtime,
and the TUI automates the rest.

The application lives in [`apps/victory-linux-suite`](apps/victory-linux-suite): that is where it is built
and released. See [`AGENTS.md`](AGENTS.md) for the repository layout and rules.

```sh
cd apps/victory-linux-suite
cargo build --release --locked
./target/release/victory-linux-suite
```

- Onboarding: [`apps/victory-linux-suite/docs/ONBOARDING.md`](apps/victory-linux-suite/docs/ONBOARDING.md)
- Troubleshooting: [`apps/victory-linux-suite/docs/TROUBLESHOOTING.md`](apps/victory-linux-suite/docs/TROUBLESHOOTING.md)
- HTML Docs (GitHub Pages): [`apps/victory-linux-suite/docs/index.html`](apps/victory-linux-suite/docs/index.html)

`victory-linux-suite` is not affiliated with the authors of Darner, ScarlettPort, VIctory, or related
projects. It does not include or distribute the game or the runtime.
