# Plan

## Scope

Chosen by the owner on 2026-12-17.

**Capture**

- Highlight the window, pane or control under the cursor, and click to take it.
- Drag a region, with a magnifier, crosshair, pixel coordinates and size.
- Move the pointer with the arrow keys, one pixel at a time or ten with Shift,
  also in the middle of a drag. Enter acts as the mouse button, so a capture can
  be finished without the mouse.
- Optionally adjust what a click or drag selected before it is copied: nudge
  its edges or type its size on a small toolbar, then click inside it or press
  Enter. Off by default, because it adds a step to every capture.
- Delayed capture, for menus.
- Repeat the last region with one hotkey.
- Scrolling capture: you scroll by hand while capta stitches the frames.
- Optionally include the mouse cursor.

One main hotkey starts a capture: click takes the highlighted element, drag
takes a region. A second hotkey repeats the last region. Delay and scrolling
start from the tray menu or a key pressed during capture.

**Edit**

- Arrows, boxes, highlighter, and text balloons with or without a pointer.
- Stickers: numbers or letters that count up by themselves, and check marks.
- Black out (the default), pixelate or blur.
- Crop, cut-out with a torn edge, resize, border and shadow.
- Paste, drop or open more images and arrange them as one.
- Copy part of the image, which can be pasted back as an image of its own.

**Output**

- Copy to the clipboard as soon as the capture is taken.
- Show a small preview in the corner for a few seconds. Click it to open the
  editor, then copy or save; ignore it to carry on.

**Library**

- Every capture is kept in the library until the owner deletes it.
- A strip of recent captures in the editor, and a full grid grouped by day.
- Search by source app or window title.
- Reopen a capture with everything still editable, including redaction.
- Warn when the library passes a size limit. Never delete by itself.
- A button that sends captures older than a chosen number of days to the trash.
- The trash is inside capta. Captures can be restored from it with their
  annotations, and it is emptied by hand.

**Settings**

- Choose whether the screen freezes or stays live during a capture.
- Choose whether a selection can be adjusted before it is copied.
- Length of the capture delay.

**Left out:** video and GIF recording, OCR, automatic export to a folder of the
owner's choice, saved tool styles, and pinning captures on screen.

## Decisions

- **Rust and native Windows APIs.** Snagit's slowness is the reason for this
  project, so no webview and no .NET runtime.
- **The editor is a separate process,** the same `capta.exe` started on demand.
  The tray app stays small, and an editor crash cannot stop captures.
- **egui for the editor and library.** The grid, search and Korean text input are
  too much to build by hand. Microsoft's `windows-reactor` (WinUI) looks more
  native but was still a preview with open crash bugs on 2026-12-17.
- **The editor's tools, look and order of work** were agreed with the owner on
  2026-12-24. Tools come before storage. New marks are red with 3 px lines,
  balloons are cream, and stickers are red circles with a white ring. Left out:
  a stamp library, a freehand pen and templates.
- **Each tool keeps its last colour and size.** Named, saved styles stay out.
- **Pictures lie below all marks, and marks move with the picture they are on.**
  A black-out can then never slide off what it hides, or end up under a pasted
  picture. An arrow between two pictures keeps each end on its own picture.
- **Cropping drops what is outside instead of hiding it,** so a picture pasted
  there later cannot bring it back. The library still has the original.
- **Copy always takes the whole image,** also while a mark is selected, because
  a mark stays selected after it is drawn. The copy tool takes a part, and
  Ctrl+D duplicates a mark.
- **`vello_cpu` draws the marks and `parley` lays out the text,** in one bitmap
  that is both shown and exported, instead of Direct2D as first proposed. Both
  are portable, so the drawing can be tested anywhere, and `vello_cpu` is
  already part of egui. Measured on an M1 Mac: 2 ms for a 1920 x 1200 image
  with seven marks, 5 ms at 3840 x 2160.
- **Blur is made from the pixelated picture,** so it never shows more than that
  does. Both are weaker than black and the editor says so.
- **SQLite plus PNG files for the library.** Originals are ordinary PNG files;
  dates, app names, window titles and annotations go in one database.
- **The library holds unredacted originals and window titles,** accepted by the
  owner so that redaction stays editable. Images exported from the editor never
  contain the pixels under a redaction. The copy made at capture time is
  unredacted, because nothing has been marked yet.
- **A trash inside capta, not the Windows Recycle Bin,** which would give back only
  the PNG without its annotations. Disk space is freed only when it is emptied,
  so trashed captures still count towards the size warning.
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
- **Capture controls come before the editor,** including repeat and delay. They
  build on the capture code, the editor does not depend on them, and the owner
  uses capture every day meanwhile. Scrolling capture stays last, because it is
  hard and the owner is content to wait for it.
- **Elastic License 2.0,** as in `xllock`.
- **Settings live in a file,** `%LOCALAPPDATA%\capta\settings.toml`, opened from
  the tray menu and read when each capture starts. A settings window can come
  once there are enough settings to need one. A mistake in the file is shown
  once as a notification, and the capture uses the defaults.
- **The overlay is drawn with GDI and plain memory, not Direct2D.** Measured
  in milestone 1 on the owner's PC (two monitors, 1920 x 2280 desktop, other
  programs using about half the CPU): painting and pushing one frame with the
  magnifier took a median of 4-9 ms and a 95th percentile of 5-18 ms. In live
  mode the 15 x 15 screen copy for the magnifier costs more, a median of 6-10
  ms per mouse move, and Direct2D would not change that.
- **Screens are copied with `BitBlt`,** without `CAPTUREBLT`, which is not
  needed for menus and tooltips with the compositor on and can make the pointer
  flicker. Copying the whole desktop took 90-270 ms, so frozen mode copies it
  on a helper thread from the moment the hotkey arrives, while the overlay
  appears (milestone 3; see Targets). The overlay is excluded
  from screen copies, so it never appears in the copy. Windows Graphics
  Capture stays unused unless HDR screens or protected windows turn out to
  need it; neither has been tried.
- **The pointer, when included, is drawn as it was when the capture started,**
  in both modes, because during the capture it is over the overlay.
- **A click takes what is highlighted, if it lies under the click.** When
  nothing has answered yet, or the highlight is stale and lies elsewhere, the
  click takes the windows at the click point, answered at once without asking
  the app: a child window, else the window, else the screen without the
  taskbar. A hung app therefore gets its window or child window, never a
  frozen capture.
- **Capture keys go through a low-level keyboard hook,** on the mouse hook's
  thread, so they never reach the app underneath. Esc moved there from a
  hotkey. The arrows, Enter, Space, Esc and D are taken only without Ctrl, Alt
  or Windows, so shortcuts such as Ctrl+Space still reach their app. Tab is
  taken only while a region is adjusted, and digits and Backspace only while
  one of its size fields is edited; the rest of the time they reach the app.
- **Enter acts as the mouse button,** and Space as pressing it: with nothing
  started Enter takes the highlight, Space starts a region at the pointer, and
  Space or Enter finishes it. An arrow pressed while the button is held starts
  the drag at once.
- **D starts a delayed capture during capture,** and so does "Capture after a
  delay" in the tray menu. capta leaves capture mode completely and shows a
  small countdown at the top right of the screen under the pointer, which never
  takes focus and is not in the shot. Clicking it, or the tray menu's cancel
  entry, cancels; the main hotkey captures at once. The length is
  `delay_seconds`, default 3 (1-60).
- **Repeat the last region with Ctrl+Alt+F11** or the tray menu. It copies at
  once. The region is any rectangle taken in this run of capta, kept in memory
  only; with none yet, or one no longer fully on the monitors, a notification
  says so.
- **Adjusting a region is off by default** (`adjust_region`). When on, a
  released drag stays: drag an edge or corner to move it, drag inside to move
  the whole region, and the arrows move the corner where the drag ended, or
  the edges last dragged. Enter or a click inside copies and Esc cancels.
  Regions narrower than about 12 px cannot be moved whole or copied with a
  click, because their edges' grips cover them; the arrows and Enter still
  work. In live mode each arrow step copies the screen for the magnifier, so a
  burst far faster than key repeat (35 presses at once) took up to about 1 s to
  catch up; held keys keep pace.
- **With adjusting on, a click on a highlight opens the adjust step too,** at
  every level the wheel reaches, and so does Enter. Until 2026-12-20 both
  copied at once; the owner changed it after trying the toolbar. The arrows
  then move the whole selection, as after a press inside a region. The fast way
  is a double-click on the highlight, which copies it in one gesture, or a
  second Enter. The second press of a double-click copies before it can mean
  anything else, because the first may have put an edge or a toolbar button
  under the pointer. With adjusting off, a click and Enter still copy at once.
- **A single click inside the region copies it,** on the release, since
  2026-12-21. Before, it took a double-click; the owner wanted to finish without
  moving the mouse to the capture button. A press that moves as far as Windows'
  drag threshold moves the region instead, and until then the region stays
  still. A click on an edge, a handle or outside the region copies nothing.
- **The adjust step has a small toolbar,** modelled on Snagit's, decided and
  built on 2026-12-18, before the editor at the owner's request. It sits just
  below the region, above it at a monitor edge, and inside it when neither
  fits, on the monitor holding most of the region and at that monitor's scale.
  It holds a capture button, width and height fields, a button to select again
  without leaving capture mode, and a cancel button. Buttons act on the press,
  because applying a typed size first can move the toolbar from under the
  pointer. A click or Tab edits a field; digits replace the size, Enter or Tab
  applies it keeping the top-left corner, and Esc leaves the field unchanged
  (a second Esc cancels). The region shows eight handles on a dashed border,
  and the edges' grip scales with the monitor so it always covers them. Enter
  and a click inside are the fast way to finish, and the step stays
  optional. The toolbar is part of the overlay, so it is never in the shot.
  Later the toolbar also gets copy, save and "open in editor" (with the
  editor), and a scrolling button (milestone 7). No video button: recording is
  out of scope. The corner preview stays until both have been used.
- **A forgotten capture ends after 60 s without input,** and any capture after
  5 minutes, instead of 60 s from the start, so adjusting a region is not cut
  off. The watchdog's limit moved to 305 s.
- **Detection is fast enough on a busy PC, because of the fallback.** With
  other programs using 70-100 % of the CPU, the first element of a capture
  arrived 105-470 ms after the hotkey, so the window from the 250 ms fallback
  is often what shows first. Later lookups in the same capture took 6-90 ms,
  and a quiet grid probe 15 ms. Measurements are in
  [docs/ui-detection.md](docs/ui-detection.md#speed-in-capta).

## Tech stack

| Part | Choice |
| --- | --- |
| Language | Rust 1.95, which `eframe` 0.38 needs |
| Tray, hotkeys, overlay, hook, detection, clipboard, preview | `windows` 0.101, called directly with no helper crates |
| Editor and library window | `eframe`/`egui` 0.38 with OpenGL (`glow`), in its own process |
| Drawing marks and text | `vello_cpu` 0.4 and `parley` 0.13, the newest that share egui 0.38's versions |
| Stored edits | JSON through `serde` |
| Library index | `rusqlite` 0.44 with bundled SQLite |
| Image files | `image` 0.25, only the PNG and JPEG formats |
| Settings | `toml` |

Versions were the latest on 2026-12-17. Add each dependency in the milestone
that first uses it.

## Milestones

Each one leaves a usable app.

1. **Region capture.** Done on 2026-12-17. Tray icon, main hotkey, overlay, drag
   with magnifier, copy to the clipboard, Esc to cancel, and the settings for
   freeze or live and for the mouse cursor.
2. **Highlighting.** Done on 2026-12-17. Element detection through UI
   Automation with child-window and window fallbacks, wheel steps out to the
   screen, click to take the highlight, in both frozen and live mode.
3. **Capture controls.** Done on 2026-12-18. Arrow keys and Enter, the setting to adjust a region
   before copying, repeat the last region, and delayed capture. Also try to
   shorten the 160-390 ms between the hotkey and the frozen picture, because
   short-lived tooltips can be missed.
   - **Adjust-step toolbar.** Done on 2026-12-18, moved forward from
     milestone 6 by the owner. The toolbar, size fields, handles on a dashed
     border and double-click to copy (see Decisions). Checked live with
     synthetic input, in frozen and live mode, on one 1920 x 1200 monitor at
     96 DPI:
     - the toolbar's position below, above and inside the region, and in all
       four corners
     - each button, typing a size (number-pad digits too), and the capture
       keys acting on the field while it is edited
     - Esc in and out of a field, select again, double-click and the handles
     - the unchanged fast paths
     - frame, handles and toolbar absent from the copied image
     - keys and clicks reaching other apps after every exit
     - the watchdog ending a capture stuck with a field open (exit code 3
       after 3.2 s)

     Not checked live: a second monitor or another DPI, which the unit tests
     cover, and the toolbar's look, because the overlay is kept out of screen
     copies.

     On 2026-12-20 a click or Enter on a highlight began to open the adjust
     step too. Checked live the same way on the second monitor (1920 x 1200 at
     0, 1080, 96 DPI), with the checks above repeated: click, double-click and
     Enter on a control with adjusting on and off, resizing a clicked control,
     and on the whole screen a double-click where the cancel button appears
     under the pointer. The wheel levels between the control and the whole
     screen are covered by unit tests only.

     On 2026-12-21 a single click inside the region began to copy it. Covered by
     unit tests only, not yet checked live.
4. **Editor.** In progress since 2026-12-24, in this order:
   1. The rules for editing (`capta-core::edit`), the drawing, and the window
      with a Korean text balloon.
   2. Opening from the tray menu, a hotkey or the adjust toolbar with the
      clipboard's image; pasting, moving, snapping, cropping, undo, copy, save.
   3. Boxes, arrows and stickers.
   4. Balloons.
   5. Highlighter, black-out, copying a part, cut-out and border.
   6. Saved captures that reopen with everything editable, and the preview.
5. **Library.** Recent strip, grid by day, search, reopening with edits, size
   warning, and the trash with restore and empty.
6. **Finishing touches.** Resizing the finished image, shadow.
7. **Scrolling capture.** Last, because it is the hardest.

## Open questions

| Question | Decide by | Notes |
| --- | --- | --- |
| Does the 20 MB memory target mean the working set or private memory? | Milestone 4 | UI Automation brought the idle working set to about 20 MB and 25-40 MB after captures, mostly shared Windows libraries. Private memory stayed at 2-5 MB. See Targets. |
| Size limit and day count? | Milestone 5 | Proposed defaults: warn at 5 GB, offer 30 days. Both adjustable. |
| Which key starts scrolling during a capture? | Milestone 7 | |
| Keep the name capta? | Before a public release | A Rust audio crate already uses it on crates.io. Products and trademarks have not been checked. |

## Waiting for Windows

The editor is being written on a Mac, where the Windows code is compiled and
linted but never linked or run. Check on the owner's PC:

- Typing Korean into a balloon: composing, clicking away in the middle of a
  syllable, Backspace inside one, and the candidate window's place. If it
  fails, compare `windows-reactor` before building further on egui.
- That the editor starts at all where only basic OpenGL is available, such as
  in a remote desktop session. If not, switch `eframe` to `wgpu`.
- Startup time and memory of the editor (see Targets).

## Targets

Guesses to test against, not measurements:

- Hotkey to visible overlay: under 100 ms. In milestone 1, from a real
  Ctrl+Alt+F12 press, the overlay appeared after 36-66 ms in live mode and
  47-66 ms in frozen mode. With the CPU at 80-100 % load from other programs,
  frozen mode took 58-222 ms, and much of that delay came before capta
  received the key. Frozen mode had its picture 160-390 ms after the hotkey.
  In milestone 2, with 70-100 % CPU load from other programs, 36 synthetic
  Ctrl+Alt+F12 presses took a median of about 100 ms (43-373 ms). capta's own
  part, from receiving the key to showing the overlay, was 38-101 ms.
  Milestone 3 measured the old and new builds one after the other, 15
  synthetic presses per mode each, on a quiet PC. The overlay was unchanged:
  capta showed it 16-27 ms after receiving the key (old build 16-32 ms), and
  the test saw it 17-30 ms after sending the key. Copying the screen on a
  helper thread from the hotkey brought the frozen picture from a median of
  75 ms (64-137 ms) to 48 ms (40-62 ms) after capta received the key. During
  earlier test runs on a busier PC it was 54-324 ms, median 103 ms (72
  captures), against 86-530 ms, median 222 ms, for the old builds.
- Memory while idle in the tray, with the editor closed: under 20 MB.
  Milestone 1 measured a working set of 11-12 MB, of which about 1.4 MB is
  private. Milestone 2 loads UI Automation at startup to wake apps early: the
  idle working set is 20.4-20.5 MB and 25-40 MB after captures, while the
  private working set stays at 2.1-4.2 MB. Task Manager's default Memory
  column shows the private figure. Whether the target is met depends on the
  open question above. Milestone 3 leaves idle memory as it was: at start a
  working set of 19.3-22.5 MB with 2.2 MB private (old build 20.1-22.5 MB
  and 2.2 MB), and 21.7-31.8 MB with 2.5-3.4 MB private after test runs.
- Preview click to usable editor: under 500 ms.

## Next step

Continue milestone 4 with the drawing and the window.
