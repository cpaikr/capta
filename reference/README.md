# Reference code

Code to read and port from. It is not part of the workspace, and capta never
depends on it.

## snap-prototype

An unmodified copy of the spike that tested whether UI element detection works
under a full-screen overlay. It does. [Findings](../docs/ui-detection.md) has
the results and the rules that came out of it.

Use it for Win32 and UI Automation calls that are known to work, not as a model
for capta's structure. [ARCHITECTURE.md](../ARCHITECTURE.md) says what to change
when porting.

| To build | Read |
| --- | --- |
| Click-through overlay, partial repaint, label | `src/overlay.rs`, `src/canvas.rs` |
| Mouse hook that swallows clicks safely | `src/hook.rs` |
| Element lookup, ancestor walk, pre-warming | `src/detect.rs` |
| Worker that always answers the newest cursor point | `src/worker.rs` |
| Selection levels and wheel stepping, with tests | `src/geom.rs` |
| Screen copy and `CF_DIB` clipboard | `src/capture.rs`, `src/canvas.rs` |
| Capture start, cancel, timeout and watchdog | `src/main.rs` |
| Checking detection with the overlay on and off | `src/selftest.rs` |

Run it from this folder's `snap-prototype` directory:

```powershell
cargo run --release
```

Ctrl+Alt+F12 starts a capture. Quit it before running capta, because both use
that hotkey. Delete the copy once capta covers everything in the table.
