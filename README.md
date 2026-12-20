# capta

A light screenshot tool for Windows, built to replace Snagit for still images.

Point at anything on screen and capta highlights the window, pane or control
under the cursor. Scroll the wheel to widen the selection, click to copy it,
and mark it up in a quick editor if needed. Past captures stay in a searchable
library on your PC.

**Status:** capture works (milestones 1 to 3 of [PLAN.md](PLAN.md)):
Ctrl+Alt+F12 or the tray icon, then click the highlighted control, scroll to
widen it out to the window or screen, or drag a region. The result is on the
clipboard. Ctrl+Alt+F11 copies the last region again, and the tray menu offers
a delayed capture. The selection can optionally be adjusted on screen first, with
a toolbar for its size. The editor and the library are not built yet.

### Capture keys

| Key | Does |
| --- | --- |
| Arrows | Move the pointer 1 pixel, also while dragging |
| Shift+arrows | Move it 10 pixels |
| Enter | Take the highlight, or finish a region |
| Space | Start a region at the pointer; Space or Enter finishes it |
| Wheel | Widen or narrow the highlight |
| D | Leave, count down, then start the capture again (for menus) |
| Esc or right-click | Cancel |

With `adjust_region = true` in the settings, a dragged region or a clicked
highlight stays on screen with handles and a small toolbar: drag its edges,
corners or middle, nudge it with the arrows (the corner or edge last dragged,
or all of it after a click), or type its width and height (click a field or
press Tab; Enter or Tab applies, Esc leaves the field). Enter, a double-click
inside the region or the toolbar's camera button copies it; the toolbar also
selects again or cancels. To copy a highlight without adjusting it,
double-click it.

## Why another screenshot tool

Snagit does the job but feels slow. ShareX, the closest free match, finds
controls by listing child windows, so inside Chrome, Electron and most
modern apps it can only highlight the whole window. capta uses UI Automation,
which sees the elements inside them.

## Build

Needs Windows 11 and Rust with the MSVC toolchain. `rust-toolchain.toml` pins
the version.

```powershell
cargo run --release
```

capta then sits in the notification area. Its settings file and log are in
`%LOCALAPPDATA%\capta`; the tray menu opens the settings file.

## Documents

- [PLAN.md](PLAN.md): scope, decisions, milestones and the next step
- [ARCHITECTURE.md](ARCHITECTURE.md): structure, built and intended
- [docs/ui-detection.md](docs/ui-detection.md): how highlighting finds elements, and what was measured
- [AGENTS.md](AGENTS.md): working rules for this repository

Licensed under the [Elastic License 2.0](LICENSE.md).
