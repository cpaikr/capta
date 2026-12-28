# capta

A light screenshot tool for Windows, built to replace Snagit for still images.

Point at anything on screen and capta highlights the window, pane or control
under the cursor. Scroll the wheel to widen the selection, click to copy it,
and mark it up in a quick editor if needed. Past captures stay in a searchable
library on your PC.

**Status:** milestones 1 to 4 of [PLAN.md](PLAN.md) are built. Capture works:
Print Screen or the tray menu, then click the highlighted control, scroll to
widen it out to the window or screen, or drag a region. The result is on the
clipboard. Ctrl+Alt+F11 copies the last region again, and the tray menu offers
a delayed capture. The selection can optionally be adjusted on screen first, with
a toolbar for its size. The editor is built but has not been tried on a PC yet.
Of the library, captures are saved and can be opened again; browsing by day,
search and the trash are still to come.

**To capture an open menu**, right-click in the app, press **Print Screen**,
then drag around the menu. Keep the default `capture = "frozen"` so the menu
stays in the picture while you select.

If Print Screen opens another capture app, quit that app. If Windows opens
Snipping Tool, turn off the [Print Screen shortcut](https://support.microsoft.com/en-us/accessibility/windows/keyboard-shortcuts-in-windows)
in Settings > Accessibility > Keyboard. Restart capta to register the key.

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
press Tab; Enter or Tab applies, Esc leaves the field). Enter, a click inside
the region or the toolbar's camera button copies it; the toolbar also selects
again or cancels. To copy a highlight without adjusting it, double-click it.

## Editor

Ctrl+Alt+F10 opens the last capture in the editor. So do the small preview shown
after each capture, the pencil on the adjust toolbar, and "Open editor" in the
tray menu.

| Tool | Key | |
| --- | --- | --- |
| Select | V | Move, scale and change what is there. Arrows move it a pixel, Shift+arrows ten |
| Box, Arrow | B, A | Shift makes a box square and an arrow straight |
| Text | T | Drag from what it is about to where the text goes, or click for text without a pointer |
| Sticker | N | 1 2 3, A B C or a check mark, counting up by themselves |
| Highlight | H | |
| Black out | K | Solid black, or weaker: pixelate and blur |
| Crop | C | Enter crops |
| Cut out | X | Take rows or columns out of the middle |
| Copy part | P | Copy only a part of the image, with Enter or Ctrl+C |

Ctrl and the wheel zoom. The middle button, or Space and the left one, moves the
zoomed image.

Paste or drop more images to arrange several as one. Copy (Ctrl+C) takes the
finished image, and Ctrl+S saves it as PNG or JPEG. Edits are kept by themselves,
and R shows earlier captures, which open with everything still editable.

"Display" at the bottom right chooses how marks look, as from a red pen or solid,
and whether the tools are in rows or float over the image. An image keeps the
style it was made with until you change it while that image is open.

What a black-out covers is not in a copied or saved image. The original stays in
the library on your PC, and so does the title of the window it came from.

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
`%LOCALAPPDATA%\capta`, and saved captures in its `library` folder. The tray menu
opens the settings file. `preview_seconds` there sets how long the preview stays,
and 0 turns it off.

## Documents

- [PLAN.md](PLAN.md): scope, decisions, milestones and the next step
- [PRODUCT.md](PRODUCT.md) and [DESIGN.md](DESIGN.md): who it is for, and how the editor looks
- [ARCHITECTURE.md](ARCHITECTURE.md): structure, built and intended
- [docs/ui-detection.md](docs/ui-detection.md): how highlighting finds elements, and what was measured
- [docs/plugins.md](docs/plugins.md): proposal for plugins that the user's own AI agent writes, with the [contract](docs/plugin-contract.md) it would follow
- [AGENTS.md](AGENTS.md): working rules for this repository

Licensed under the [Elastic License 2.0](LICENSE.md).
