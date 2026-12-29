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
- Capture open menus with Print Screen, or start a delayed capture.
- Repeat the last region with one hotkey.
- Scrolling capture: scroll by hand or let capta drive a detected pane.
- Optionally include the mouse cursor.

One main hotkey starts a capture: click takes the highlighted element, drag
takes a region. A second hotkey repeats the last region. Delay starts from the
tray menu or D. Use S, the adjust toolbar or a pane arrow for scrolling.

**Edit**

- Arrows, boxes, highlighter, and text balloons with or without a pointer.
- Stickers: numbers or letters that count up by themselves, and check marks.
- Black out (the default), pixelate or blur.
- Crop, cut-out with a torn edge, resize, border and shadow.
- Paste, drop or open more images and arrange them as one.
- Copy part of the image, which can be pasted back as an image of its own.
- Marks as from a red pen, or solid ones. Tools in two rows, or in small bars that
  float over the image. The user switches both in the editor.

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
- Check for stable GitHub releases every 24 hours by default. The tray also
  checks on request. Downloads and replacement of capta.exe stay manual.

**Left out:** video and GIF recording, OCR, automatic export to a folder of the
owner's choice, saved tool styles, and pinning captures on screen.

**Later:** full macOS support, decided by the owner on 2026-12-24. Windows comes
first. See milestone 8.

## Decisions

- **Rust and native Windows APIs.** Snagit's slowness is the reason for this
  project, so no webview and no .NET runtime.
- **English and Korean.** The language button beside Display, or at the top
  right with floating tools, switches both processes. Until a language is chosen, Korean Windows uses Korean and all other display languages use English.
- **The editor is a separate process,** the same `capta.exe` started on demand.
  The tray app stays small, and an editor crash cannot stop captures. An open
  or minimised editor handles later requests. Closing the window ends the
  process and frees its memory, as the owner chose on 2026-12-28. The requested
  image loads before recent thumbnails, which are skipped when the strip is closed.
- **egui for the editor and library.** The grid, search and Korean text input are
  too much to build by hand. Microsoft's `windows-reactor` (WinUI) looks more
  native but was still a preview with open crash bugs on 2026-12-17.
- **The editor is drawn with Direct3D 12 (`wgpu`), not OpenGL,** since
  2026-12-25. Where Windows has only its basic OpenGL, as in a remote desktop
  session or without a graphics driver, the editor ended at once. Direct3D draws
  in software there. The price is a slower start and more memory, see Targets.
- **The editor's tools, look and order of work** were agreed with the owner on
  2026-12-24. Tools come before storage, and new marks are red. Left out: a stamp
  library, a freehand pen and templates.
- **Expanded canvas** defaults to transparent. Background beside Display sets
  transparent, white or black for all captures. Text balloons stay white.
- **Two styles of marks and two layouts,** kept by the owner on 2026-12-24 out of
  the five sets and three layouts shown. The default is marks as from a red pen,
  with tools in two rows. The others are solid marks with text on white cards, and
  tools that float over the image. The Display menu at the bottom right of the
  editor switches both, and capta remembers them.
- **An image keeps the style it was made with,** so an earlier capture looks the
  same when it is opened again. Choosing the other style changes the open image at
  once, and new ones start with it. It is a setting and not a step, so undo leaves
  it alone.
- **The window is dark in both layouts.** The owner also saw a light one and did
  not ask for it. It could become one more choice in the same menu.
- **Each tool keeps its last colour and size.** Named, saved styles stay out.
- **Pictures lie below all marks, and marks move with the picture they are on.**
  A black-out can then never slide off what it hides, or end up under a pasted
  picture. An arrow between two pictures keeps each end on its own picture.
- **Cropping and cutting out drop pixels instead of hiding them,** so neither
  pasting there later nor pulling out a picture's edge can bring them back.
  Only undo does. The library still has the original. Trimming a picture by its
  edge hides, and can be taken back at any time.
- **What a black-out hid stays hidden.** After anything moves, capta compares
  with the state before and adds black where something hidden would show. It may
  cover a pixel too much, and never one too little. Undo uncovers something, and
  so does moving or deleting the black-out itself. A mark of your own is not kept
  under it, as the owner decided on 2026-12-25: moved or duplicated, a text can
  come out from under a black-out, and in a balloon that is partly blacked out,
  typing more or making the text larger can push words out. The user sees both.
- **A black-out remembers which pictures it hides a part of,** from the moment one
  of them moves. So a picture that is moved about gets no more black, wherever it
  passes. Two things still leave black that is not needed. A black-out that hid
  a part of two pictures stays on the one that did not move. And a text that
  comes under a black-out of another picture gets one of its own.
- **The parts of a cut-out stay one picture,** also beside another one (owner,
  2026-12-25). They move, scale and go together, with their seam. Trimming takes
  the parts that end at that side. A cut that goes through two pictures leaves a
  seam on each.
- **Pasting an image keeps cropped balloon text hidden** (owner, 2026-12-26).
  Words outside the canvas after a crop or an edge cut stay out of the gap, the
  copy and the saved image. The full text stays editable in the library. Changing
  the text shows it in full again. Paste still leaves room for whole marks, so
  the rest of a cropped arrow, box or sticker can show in the gap.
- **Edits are saved by themselves,** also while typing. What the library refuses
  is kept and tried again every two seconds, and closing the window with
  something unsaved warns once.
- **Ctrl+Alt+F10 opens the editor,** and so do the tray menu, the preview and a
  pencil button on the adjust toolbar. It shows the capture that is on the
  clipboard with everything editable, else what a running editor shows, else the
  image on the clipboard. The editor's own copy carries the number of its
  capture for this, in a clipboard format only capta reads.
- **The preview shows for 5 s,** set by `preview_seconds`; 0 turns it off.
- **Copy always takes the whole image,** also while a mark is selected, because
  a mark stays selected after it is drawn. The copy tool takes a part, with Copy
  or Enter, and Enter does nothing while no part is chosen. Ctrl+D duplicates a
  mark.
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
- **Print Screen starts capture** now that the owner is retiring Snagit.
  It avoids Alt, which can dismiss a menu before the shortcut reaches capta.
  Frozen mode keeps the menu in the picture while selecting.
- **Capture controls come before the editor,** including repeat and delay. They
  build on the capture code, the editor does not depend on them, and the owner
  uses capture every day meanwhile. The owner moved scrolling capture ahead
  of the remaining library work on 2026-12-29.
- **Elastic License 2.0,** as in `xllock`.
- **Settings live in a file,** `%LOCALAPPDATA%\capta\settings.toml`, opened from
  the tray menu and read when each capture starts. Settings in the tray and editor
  controls capture preferences and all three global shortcuts. Apply registers
  new keys before releasing old ones. A conflict keeps the old settings. A mistake in the file is shown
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
  A pencil button that opens the region in the editor came with the editor.
  The owner chose B Compact on 2026-12-29. Capture, Edit and Scroll have
  labels below their icons. The camera stays near-black on orange.
  See `DESIGN.md` for the spacing and colours.
  The scrolling button starts manual stitching (milestone 7). No video button: recording is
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
| Editor and library window | `eframe`/`egui` 0.38 with Direct3D 12 (`wgpu` 30), in its own process |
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
4. **Editor.** Built on 2026-12-24, and still to be tried on Windows; see
   "Waiting for Windows". Opening from the tray menu, the hotkey, the preview or
   the adjust toolbar; pasting, dropping, moving, scaling, snapping and trimming
   pictures; boxes, arrows, stickers, balloons, highlighter and black-out; crop,
   cut-out, copying a part, border, undo, copy and save. Every capture is saved
   and reopens with everything editable. Two styles of marks and two layouts, to
   choose in the Display menu. Covered by tests that work the whole window in both
   layouts on a Mac, with Korean composed as Windows reports it, and looked at in
   pictures rendered there.
5. **Library.** Recent and Trash support Ctrl-click and Shift-click to move or
   restore groups with edits intact. The grid by day, search, size warning, age-based moves and
   emptying Trash remain. Library version 2 requires the new build.
6. **Finishing touches.** Resizing the finished image, shadow.
7. **Scrolling capture.** Brought forward at the owner's request (2026-12-29).
   - Manual first. Press S over a highlight or during a drag, or use the
     adjust toolbar. Return input to the app and capture the live region.
   - Offer automatic down and right arrows on detected scrollable panes.
     For both axes, sweep alternate rows in opposite directions.
   - Keep a fixed orange dashed frame visible through manual and automatic
     scrolling. Dim the surroundings as in normal capture. Let input through
     and exclude the overlay, growing preview
     and Done and Cancel controls from copies.
     If overlap is lost, keep the good image and guide the user back.
     Enter copies and saves through the usual preview path. Esc discards.
   - Check on Windows with a browser, a nested pane and a wide spreadsheet.
     Verify slow and fast scroll, repeated rows, pinned headers, full screen,
     cancellation, timeout, and that no controls appear in the result.
8. **macOS.** The whole app: capture, highlighting, hotkeys, menu bar, clipboard,
   preview, file dialogs and the editor. `capta-core` and `capta-editor` need no
   Windows and can be reused. What the `capta` crate does needs a Mac version of
   its own, with permission for screen recording and accessibility. No design yet.

## Open questions

| Question | Decide by | Notes |
| --- | --- | --- |
| Does the 20 MB memory target mean the working set or private memory? | Milestone 4 | UI Automation brought the idle working set to about 20 MB and 25-40 MB after captures, mostly shared Windows libraries. Private memory stayed at 2-5 MB. See Targets. |
| Size limit and day count? | Milestone 5 | Proposed defaults: warn at 5 GB, offer 30 days. Both adjustable. |
| Can users add functions of their own as plugins? | After milestone 5 | Proposed in [docs/plugins.md](docs/plugins.md): the user's own AI agent writes an outside program, which the editor starts with the finished image. |
| Do stickers keep lining up with each other? | Before milestone 5 | The scope doesn't mention it. A sticker dragged to within about 3 pixels on screen of another one's row or column jumps into line with it, and a line shows it. Shift turns that off, and a plain click places a sticker exactly. Without it, about 35 lines go; pictures still snap. The owner kept it on 2026-12-25, to discuss after using it on Windows. |
| Does the cut-out keep the choice to hide its seam? | Before milestone 5 | The scope says "torn edge" and names no choice. "Show the seam" is on at first and remembered. Switched off, nobody can see that something is missing. Without the choice, about 14 lines go. Kept on 2026-12-25 to discuss together with the stickers. |
| Keep the name capta? | Before a public release | A Rust audio crate already uses it on crates.io. Products and trademarks have not been checked. |

## Waiting for Windows

Check the English and Korean tray commands and quiet notifications on Windows.
Try a manual check offline, then retry with automatic checks disabled.
With a newer release available, verify the versioned action survives restart,
declining leaves the browser closed and confirming opens GitHub Releases.

A Windows machine in CI runs all tests and then uses capta with real keys and
clicks: captures, the tray menu, the preview and the editor, with Korean typed into
it, see `scripts/windows-check.ps1`. It has one small screen at 100 % and no
graphics card. The rest needs the owner's PC, once and in this order:

1. **Start.** `cargo run --release`, then set `adjust_region = true` with "Open
   settings file". Press Print Screen at once after choosing that, about ten
   times: each press starts a capture. If one does not, the hotkey is lost while
   the file opens, which one line in `app.rs` mends.
2. **Capture** on both monitors, frozen and live. A quick drag right after the
   hotkey shows its rectangle at once. The buttons under the region look like the
   editor's, with a near-black camera on the orange one. While a width is typed and
   the pointer is at the region's corner, the text at the magnifier does not say
   "Enter: copy". The preview is in the corner of the right monitor and never in the
   next shot. After D, the countdown never shows a 0; if it does, one line in
   `capture.rs` mends it. If the monitors differ in size:
   - Drag a region over both that takes in the corner without a monitor. Ctrl+Alt+F11
     takes it again.
   - Push the pointer against the edge of the smaller one. The highlight should stay
     on what is there and not jump to the whole screen.
   - Click a window that hangs below the smaller one. The copy should have no black
     strip.
3. **Capture over a program that runs as administrator.** Click into Task
   Manager, press Print Screen, move over Task Manager, click a harmless spot,
   press Esc. The crosshair should follow, the click should take the capture. If
   it stands still and the click reaches Task Manager, Windows keeps the mouse
   from capta there, and the capture should end with a message that says so.
4. **Bring the editor to the front** from the preview, the pencil button and the
   tray menu, each when it is closed, open and minimised. At 150 % the window is
   inside the screen, and it opens next time as it was left. After Ctrl+Alt+F10 in
   Excel or Word, no key tips show there.
5. **Type Korean into a balloon** and press the Hanja key: the window with the
   candidates opens beside the text. Typing itself passes in CI, also with a double
   consonant, Backspace inside a syllable and a click away in the middle of one. If
   it fails on the PC, compare `windows-reactor` before building further on egui.
6. **Copy and paste.** A copy goes into Excel, Word, Outlook and KakaoTalk, and
   images copied there go into the editor, transparent ones too. Ctrl+Alt+F10
   after a copy opens it with its marks still editable, also with Win+V, the cloud
   clipboard or a remote desktop in use; those may change the clipboard's number,
   and then a flat image opens. Try it during a capture and while the editor
   closes, too.
7. **Look and feel,** at 150 % and with Korean text in both styles of marks: the
   names under the tools in a window half a screen wide, the Display menu, the
   floating tools, a check box, and the reason that shows at a grey button. The
   window redraws behind the open and save dialogs. The wheel zooms and scrolls in
   even steps, with the mouse and the touchpad. Switch to Korean in each layout,
   check the next tray menu and preview, and restore an edited capture from Trash.
8. **Speed.** From a click on the preview until the editor can be used, less than
   half a second. Its memory in Task Manager, next to the 290 MB in CI. Pull the
   corner of a full-screen capture to several times its size: if the editor gets
   slow or closes, the size needs a limit.
9. **The times in `capta.log`,** next to those before (see Targets). For each
   capture: "overlay shown at" 16 to 32 ms, "frozen at" 40 to 62 ms on a quiet PC
   and about 100 on a busy one, "frames" with a median of 4 to 9 ms, and "lookups"
   with 6 to 90 ms. If they are no worse, the lines and the code behind them can
   go. That is group 7 of the audit of 2026-12-25, 144 lines.

Four more were only read in the code. They are rare, so nobody has to try them:

- Capture the Calculator. The library should file it under its own name and not
  under `ApplicationFrameHost.exe`. It matters once the library can be searched by
  app (milestone 5).
- Set the slowest key repeat in Windows and hold D down through the whole
  countdown. The countdown should not start again. In CI, with the usual repeat, it
  did not.
- Take three captures within three seconds, with an arrow key held from the first
  into the second. The third should not miss that key's first press.
- If Windows refuses the editor a thread at its start, it should say at once that
  nothing is saved. It says so only when it is closed.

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
  The editor in the same program costs the tray nothing: in CI, on 2026-12-25, it
  had a working set of 18.1 MB with 2.8 MB private, and neither Direct3D nor
  OpenGL was loaded.
- Preview click to usable editor: under 500 ms. Not measured on a PC yet. The
  Windows machine in CI has two slow cores and no graphics card, so everything is
  drawn in software. There a release build took a median of 0.3 s from its start
  to its first picture, and 0.8 s until a capture of 1600 x 1000 showed. With
  OpenGL, which Mesa drew in software, it was 0.2 s and 0.3 s. The editor's private
  memory was 290 MB instead of 75 to 95 MB (12 starts each, 2026-12-25).
  Since 2026-12-28 the editor starts reading the image during graphics setup.
  With a synthetic 1600 x 1000 image on the Mac, the median library read took
  51 ms alone and 167 ms with 40 thumbnails first (15 runs each, test build).
  Windows click-to-ready time still needs measuring.

## Next step

Verify the milestone 7 scrolling checks above on Windows. Manual and automatic
capture are implemented, including a live preview and recovery guidance.

Check Print Screen on Windows with an open right-click menu and submenu.
Confirm both stay visible while dragging and appear in the copy in frozen mode.

Go through "Waiting for Windows" on the owner's PC, in one sitting.
Then discuss with the owner whether two features stay: stickers that line up
with each other, and the choice to hide the seam of a cut-out (see "Open
questions"). Then milestone 5.
