# capta

A light screenshot tool for Windows, built to replace Snagit for still images.

Point at anything on screen and capta highlights the window, pane or control
under the cursor. Scroll the wheel to widen the selection, click to copy it,
and mark it up in a quick editor if needed. Past captures stay in a library on your PC.

**Status:** milestones 1 to 4 of [PLAN.md](PLAN.md) are built. Capture works:
Print Screen or the tray menu, then click the highlighted control, scroll to
widen it out to the window or screen, or drag a region. The result is on the
clipboard. Ctrl+Alt+F11 copies the last region again, and the tray menu offers
a delayed capture. The selection can optionally be adjusted on screen first, with
a toolbar for its size. The editor runs on Windows and supports English and Korean.
Recent includes Trash and restore. Browsing by day, search and emptying Trash
are still to come.

**To capture an open menu**, right-click in the app, press **Print Screen**,
then drag around the menu. Keep the default `capture = "frozen"` so the menu
stays in the picture while you select.

If Print Screen opens another capture app, quit that app. If Windows opens
Snipping Tool, turn off the [Print Screen shortcut](https://support.microsoft.com/en-us/accessibility/windows/keyboard-shortcuts-in-windows)
in Settings > Accessibility > Keyboard. In capta, choose **Settings > Global
shortcuts** and click **Apply** to try the shortcut again.

### Settings

Click the gear beside Display (beside the language switch in floating tools)
or choose **Settings** from the tray menu.

- **Global shortcuts** lets you change or disable Capture region, Repeat last
  region and Open editor. Pick a modifier and a key. Letters and numbers need
  Ctrl or Alt. Choose **Off** in the key list to disable a shortcut. This tab
  also links to Windows keyboard settings.
- **Capture** controls whether the screen freezes, whether the pointer appears,
  and whether you can adjust the selection. Set the delay and preview in
  seconds. A preview duration of zero hides the preview.
- **Restore defaults** resets the current tab. **Apply** saves both tabs.
  If Windows refuses a shortcut, choose another or turn it off. Your previous
  shortcuts remain active until the changes succeed.

### Updates

Choose **Check for updates…** in the tray menu at any time. By default capta
also checks GitHub for a stable release once every 24 hours. To turn that off,
clear **Automatically check for updates** under **Settings > Capture** and
click **Apply**. The manual check still works.

The request sends no captures, window titles, settings or device identifiers.
The tray remembers the last attempt and release versions in
`%LOCALAPPDATA%\capta\updates.json`. A failed background check stays silent.

When an update is available, choose **Get capta** with the new version number
in the tray menu. Confirm to open [GitHub Releases](https://github.com/cpaikr/capta/releases).
Download **capta.exe**, close the editor and choose **Exit** in the tray menu.
Replace your old executable with the download and run it again. Your settings
and library stay in place.

### Capture keys

| Key | Does |
| --- | --- |
| Arrows | Move the pointer 1 pixel, also while dragging |
| Shift+arrows | Move it 10 pixels |
| Enter | Take the highlight, or finish a region |
| Space | Start a region at the pointer; Space or Enter finishes it |
| Wheel | Widen or narrow the highlight |
| S | Start scrolling capture on the highlight or the region being dragged or adjusted |
| D | Leave, count down, then start the capture again (for menus) |
| Esc or right-click | Cancel |

With `adjust_region = true` in the settings, a dragged region or a clicked
highlight stays on screen with handles and a small toolbar: drag its edges,
corners or middle, nudge it with the arrows (the corner or edge last dragged,
or all of it after a click), or type its width and height (click a field or
press Tab; Enter or Tab applies, Esc leaves the field). Enter, a click inside
the region or the toolbar's camera button copies it; the toolbar also selects
again or cancels. To copy a highlight without adjusting it, double-click it.

## Scrolling capture

Press **Print Screen** and hover over the pane you want. If an orange arrow
appears, click it to capture down, right, or both from the current position.
Capta scrolls the pane and finishes at the edge. The diagonal arrow sweeps a
row at a time. Only complete rows are saved if you stop it early.

For manual capture, press **S** over a highlight or while still dragging a
rectangle. With adjustment on, you can also click the scrolling button beside
the pencil. Leave toolbars and scrollbars outside your rectangle when possible.
The selection switches to live capture even in frozen mode. A dashed orange
frame stays fixed around the area while you scroll. The desktop outside it
dims just as it does during normal capture. The overlay stays out of the copy
and lets clicks and wheel input through. Scroll slowly down
or right in the app, one direction per capture. Watch the thumbnail and pixel
count grow. If the preview stops growing, scroll back until the frames overlap,
then continue more slowly. Repeated patterns and animated content can prevent
a reliable match.

**Done** or **Enter** copies and saves the stitched image. **Esc** or **Cancel**
discards it. The usual corner preview opens the editor. Repeat captures the
visible region again. A capture stops growing at 32 million pixels or 65,535
pixels on either side. It expires after a minute without progress or five
minutes total. Automatic scrolling requires a Windows UI Automation scroll
provider. If it stops responding, continue by hand.

## Editor

Ctrl+Alt+F10 opens the last capture in the editor. So do the small preview shown
after each capture, the pencil on the adjust toolbar, and "Open editor" in the
tray menu. Leave the editor open or minimise it to reuse the same window for
the next capture. Closing it releases the editor process.

Capta follows the Windows display language until you choose one. Korean
Windows uses Korean. Other display languages use English. Existing saved
language choices take priority.

Choose **한국어** near Display at the bottom right, or at the top right with
floating tools. **English** switches back. The editor, capture controls, preview
and tray use the same language. The setting survives a restart.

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

Right-click a thumbnail in **Recent** and choose **Move to Trash**. To bring it
back, open **Trash** at the left of the strip and click the thumbnail. Originals
and edits stay on disk. Moving a capture to Trash leaves the clipboard alone.

In **Recent** and **Trash**, Ctrl-click toggles individual thumbnails. Shift-click
selects a range on the current page. Ctrl+Shift-click adds a range. Right-click
a checked thumbnail to move or restore the whole selection. Esc clears it.

Opening a library in this build upgrades it to version 2. Older builds cannot
open the upgraded library.

Choose **Background** beside Display to set the canvas to **Transparent**
(the default), **White**, or **Black**. Capta remembers the choice across
captures. The checkerboard shows transparent space and stays out of the copy.
PNG files and apps that paste PNG keep transparency. JPEG and older clipboard
readers use white where the image is transparent.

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
