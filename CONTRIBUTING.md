# Contributing to StackPad

## Report a bug

Include your Windows version, the StackPad version from **App Settings → About StackPad**, and whether you ran a development or release build. List the steps to reproduce the issue and what you expected to happen. A minimal sample project, screenshot, or short log excerpt can help. Remove secrets, `.env` values, and private paths before sharing.

For a feature or larger change, open an issue first to agree on the behavior and scope. The [project brief](PROJECT_BRIEF.md) explains the product decisions, and the [implementation plan](PLAN.md) tracks current work.

## Set up the project

Follow [Run from source](README.md#run-from-source) to install the Windows prerequisites and launch the desktop app. Check [AGENTS.md](AGENTS.md) for repository conventions and test requirements.

- `crates/stackpad-core/` owns detection, process control, storage, and logs.
- `app/src/` handles desktop commands and runtime state; `app/ui/` renders the interface.
- `crates/stackpad-cli/` provides a terminal interface for detecting and running projects.

## Verify your changes

Run these checks from the repository root:

```powershell
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
npm --prefix app run build
```

For a UI change, open the approved [StackPad UI reference](docs/StackPad%20UI.fig) in OpenPencil. Follow the setup at the top of [`tests/charcoal-visual.cjs`](tests/charcoal-visual.cjs), run the browser suite, and check the layout at the minimum and normal window sizes. Use an isolated app profile when testing project storage or environment settings.

## Open a pull request

Explain what changed, why, and how you checked it. Link the issue when there is one, and add before-and-after screenshots for visible changes. Keep unrelated changes in separate pull requests.
