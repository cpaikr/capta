# capta

A light screenshot tool for Windows, built to replace Snagit for still images.

Point at anything on screen and capta highlights the window, pane or control
under the cursor. Scroll the wheel to widen the selection, click to copy it,
and mark it up in a quick editor if needed. Past captures stay in a searchable
library on your PC.

**Status:** scaffold only. The app does nothing yet. A separate prototype in
[`reference/`](reference/README.md) shows the highlighting and copying working.

## Why another screenshot tool

Snagit does the job but feels slow. ShareX, the closest free match, finds
controls by listing child windows, so inside Chrome, Electron and most
modern apps it can only highlight the whole window. capta uses UI Automation,
which sees the elements inside them.

## Build

Needs Windows 11 and Rust with the MSVC toolchain. `rust-toolchain.toml` pins
the version.

```powershell
cargo run
```

## Documents

- [PLAN.md](PLAN.md): scope, decisions, milestones and the next step
- [ARCHITECTURE.md](ARCHITECTURE.md): intended structure
- [docs/ui-detection.md](docs/ui-detection.md): what the prototype proved and measured
- [AGENTS.md](AGENTS.md): working rules for this repository

Licensed under the [Elastic License 2.0](LICENSE.md).
