# snap-prototype

Throwaway spike for a lightweight native Snagit alternative. It answers one question:
can UI Automation (UIA) find the element under the cursor, responsively, while a
full-screen capture overlay is displayed? It highlights the element under the cursor the
way Snagit does during capture. There is no editor, tray icon, scrolling capture or
settings.

## Build and run

Requires the Rust MSVC toolchain (tested with 1.92) on Windows 11.

```
cargo build --release
cargo test
target\release\snap-prototype.exe              # interactive
target\release\snap-prototype.exe --selftest   # automated check, about 5-20 s
```

## Controls

| Input | Action |
| --- | --- |
| Ctrl+Alt+F12 | Enter capture mode. Snagit's Print Screen is left alone. If another app owns the hotkey, the program prints the error and exits. |
| Mouse move | Highlight the element under the cursor. |
| Wheel up / down | Step out to an ancestor / back in. Ancestors with the same rect are skipped. The last two steps out are the monitor under the cursor without its taskbar, then the whole monitor. |
| Left click | Copy the highlighted pixels to the clipboard (CF_DIB) and leave capture mode. |
| Esc or right click | Cancel. |
| Ctrl+C in the console | Quit. |

Capture mode ends on its own after 60 s. If the UI thread itself is stuck, a watchdog
thread terminates the process at 65 s.

The label shows the size, the UIA control type, the ElementFromPoint latency (and total
detection time), the detection source (`UIA`, `child HWND`, `window`, `work area` or
`screen`), and the ancestor
level.

## How it works

- **Overlay** (`overlay.rs`): a single `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST
  | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` popup covers the virtual desktop. It is painted
  with per-pixel alpha through `UpdateLayeredWindowIndirect`, and only the changed
  region is pushed. It is click-through, so `WindowFromPoint` and UIA
  `ElementFromPoint` both see the app underneath. The self-test measured no overlay hits.
  `WDA_EXCLUDEFROMCAPTURE` keeps it out of screen captures.
- **Input** (`hook.rs`): a `WH_MOUSE_LL` hook runs on its own thread. It swallows
  buttons and wheel, and acts on button release. Releases whose press happened before
  capture are passed through. The callback only stores atomics and calls `PostMessageW`.
- **Detection** (`worker.rs`, `detect.rs`): one COM MTA worker owns the UIA client
  (`CUIAutomation8`; connection timeout 400 ms, transaction timeout 800 ms).
  - The UI thread overwrites a single "latest point" slot, so the worker always
    resolves the newest point and drops stale ones.
  - Per point, the worker runs `WindowFromPoint` (no cross-thread messages), then
    `ElementFromPointBuildCache` (rect, control type, pid, hwnd, offscreen). It posts
    the leaf result at once, then walks ancestors with `GetParentElementBuildCache` for
    at most 250 ms. The walk stops if a newer point is waiting.
  - The chain is UIA ancestors, the top-level window, then the monitor
    without its taskbar, then the whole monitor. The step without the taskbar is skipped
    if it would repeat a maximized window, if the taskbar auto-hides, or if the cursor
    is on the taskbar. Child HWNDs are
    used only if UIA gave nothing. A level covering the whole monitor or more is
    replaced by the monitor, so a window larger than one monitor cannot be selected
    whole.
  - Rects are clipped to the window's DWM frame and to the virtual desktop. Empty,
    narrower than 6 px, offscreen, not containing the cursor, or not enclosing the
    previous level: all dropped (`geom.rs`, unit-tested).
  - If no result arrives for 250 ms, the UI thread shows the HWND-only chain instead.
  - Visible windows are pre-warmed through UIA at startup and on each capture, because
    Chromium/Electron build their accessibility tree lazily.
- **Copy** (`capture.rs`): hide the overlay, `DwmFlush`, `BitBlt(SRCCOPY | CAPTUREBLT)`
  from the screen DC, then `CF_DIB` onto the clipboard.
- **DPI**: per-monitor aware v2. All coordinates are physical virtual-desktop pixels;
  negative ones are covered by unit tests. The label font scales with the DPI of the
  monitor under the selection.
- **Cleanup**: every exit path calls `end_capture`: unhook, unregister Esc, hide.
  - `panic = "abort"` in both profiles, so any panic kills the process and Windows
    removes the hook and the overlay.
  - A hook thread that starts after its 2 s install timeout removes its own hook.

## Self-test

`--selftest` does not move the mouse and installs no hook. It runs the real overlay and
the real worker over a 6x4 grid per monitor in three passes: overlay off, overlay on
(highlight painted per point), overlay off again. The second off pass measures how much
the desktop itself changed.

It prints, per process:

- leaf detection source counts;
- ElementFromPoint, leaf-shown and full-chain latency (median/p95/max);
- on=off1, off2=off1 (noise) and on=either agreement;
- UIA errors;
- points that resolved to the overlay.

It also runs two controls:

- whether the overlay really was the topmost window at those points;
- pixel equality of a 240x240 capture with the overlay shown, with and without the
  capture exclusion, against the commit-path capture.

Only process names, control types, counts, rects and timings are printed.

## Known limits / untested

- Not tested live, because they need real input on the user's desktop: hook
  swallowing, wheel stepping, left-click copy to the clipboard, Esc/right-click
  cancel, the 60 s watchdog in capture mode, and the UIA-slow HWND fallback. The
  decision logic is unit-tested (`hook.rs`, `geom.rs`); the clipboard payload format
  is unit-tested (`canvas.rs`).
- Not tested with negative coordinates on real hardware (the test machine's monitors
  are stacked at y=0 and y=1080), or with mixed-DPI monitors.
- Latency depends heavily on the target app and on system load. Measured medians ranged
  from about 10 ms to over 200 ms on the same windows. Excel's UIA provider is
  noticeably slower than Chromium's, and the explorer desktop occasionally takes
  seconds.
- Keyboard input other than Esc still reaches the focused app during capture.
- For a selection spanning monitors, the label can land in the dead area of a
  non-rectangular virtual desktop.
- A display change during capture cancels it.
