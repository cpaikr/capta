# Plan

## Scope

Chosen by the owner on 2026-12-17.

**Capture**

- Highlight the window, pane or control under the cursor, and click to capture.
- Drag a region, with a magnifier, crosshair, pixel coordinates and size.
- Delayed capture, for menus.
- Repeat the last region with one hotkey.
- Scrolling capture.

**Edit**

- Arrows, boxes, highlighter and text.
- Step numbers that count up by themselves.
- Blur, pixelate or black out.
- Crop, cut-out with a torn edge, resize, border and shadow.

**Output**

- Copy to the clipboard as soon as the capture is taken.
- Optionally open a quick editor, then copy or save.

**Settings**

- Choose whether the screen freezes or stays live during a capture.

**Left out:** video and GIF recording, OCR, a capture library, automatic saving
to a folder, and pinning captures on screen.

## Decisions

- **Rust and native Windows APIs.** Snagit's slowness is the reason for this
  project, so no webview and no .NET runtime.
- **UI Automation for highlighting,** falling back to child windows, then the
  whole window. The prototype showed this works under a full-screen overlay.
- **The wheel widens the selection:** element, its parents, the window, the
  screen without the taskbar, the whole screen. "Screen" means the monitor under
  the cursor. The owner tried the wheel and asked for the two screen steps.
- **Freezing the screen is a setting,** chosen by the owner, so capta supports
  both modes. Frozen keeps menus and tooltips in the shot. Live shows the screen
  as it changes and copies it after the overlay is hidden. Highlighting reads
  the live app in both modes, so a frozen picture can disagree with it.
  The proposed default is frozen.
- **New code, not a grown prototype.** The prototype tested one risk and was not
  designed to carry an editor or more capture modes. It stays in `reference/`.
- **Ctrl+Alt+F12 during development,** because Snagit still owns Print Screen.
  Move to Print Screen when capta replaces it.
- **Elastic License 2.0,** as in `xllock`.

## Milestones

Each one leaves a usable app.

1. **Region capture.** Tray icon, hotkey, overlay, drag with magnifier, copy to
   the clipboard, Esc to cancel, and the freeze or live setting.
2. **Highlighting.** Element detection and wheel steps, at least as good as the
   prototype.
3. **Quick editor.** Arrows, boxes, highlighter, text, step numbers, redaction,
   crop, undo, copy and save.
4. **Delay and repeat.**
5. **Finishing touches.** Cut-out, resize, border, shadow.
6. **Scrolling capture.** Last, because it is the hardest.

## Open questions

| Question | Decide by | Notes |
| --- | --- | --- |
| Edit settings in a file or a window? | Milestone 1 | Proposed: a small settings file opened from the tray menu, and a window once there are enough settings to need one. |
| Draw the overlay with GDI or Direct2D? | Milestone 1 | GDI painting took about 3-7 ms per highlight change in the prototype. The magnifier repaints on every mouse move, so measure that first. |
| Copy the screen with `BitBlt` or Windows Graphics Capture? | Milestone 1 | `BitBlt` worked in the prototype. HDR screens and protected windows are untested. |
| Is detection fast enough on a busy PC? | Milestone 2 | See the timings in [docs/ui-detection.md](docs/ui-detection.md). |
| Build the editor on Direct2D or egui? | Milestone 3 | Compare Korean text input, startup time and memory with a small test of each. |
| Keep the name capta? | Before a public release | A Rust audio crate already uses it on crates.io. Products and trademarks have not been checked. |

## Targets

Guesses to test against, not measurements:

- Hotkey to visible overlay: under 100 ms.
- Memory while idle in the tray: under 20 MB.

## Next step

Start milestone 1. Build tray, hotkey, overlay, drag and copy as one thin path
in live mode, which the prototype already shows working. Then add frozen mode
and its setting, and the magnifier last.
