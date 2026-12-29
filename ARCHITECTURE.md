# Architecture

**Status:** milestones 1 to 3 are built: the tray process, the capture state
machine, the overlay, the mouse and keyboard hooks, the clipboard copy,
highlighting with its detection thread, the capture controls (keys,
adjusting a region, repeat and delay), and the adjust step's toolbar. Milestone 4
is built too: the editor, saving every capture, and the preview. It runs on the
Windows machine in CI and has not been tried on a PC yet (see "Waiting for
Windows" in `PLAN.md`). The editor and capture controls support Korean and
English. Recent supports moving captures to Trash and restoring them. The grid,
search, size warning and emptying Trash are to come. Manual and automatic
scrolling capture and tray update checks are implemented. Desktop verification is pending.

## Three crates

| Crate | Holds | Must not hold |
| --- | --- | --- |
| `capta-core` | Rules: rectangles, selection levels, capture states, the editable image and its annotations, scroll stitching | Windows calls, `unsafe`, threads, clocks, drawing of marks |
| `capta-editor` | The editor: drawing an edited image, its window, and the library's files | Windows calls, `unsafe`, rules that need no fonts or window |
| `capta` | Windows: tray, hotkeys, overlay, mouse hook, UI Automation, screen copy, clipboard, preview, file dialogs, starting the editor | Rules that could be tested without a desktop |

`capta-editor` is separate because nothing in it needs Windows: it can be run,
looked at and tested on any system. What it needs from Windows it asks for
through one trait, `Host`, that `capta` implements.

### Where things are

| `capta-core` module | Holds |
| --- | --- |
| `capture` | The capture `Session`: events in, redraw, lookups, a pointer move or end out; capture keys, adjusting what a drag, click or Enter selected, the click that copies it, double-clicks, stale answers, the 250 ms fallback and the time limits. Also the rules for repeating the last region and the countdown's seconds |
| `highlight` | Turning what was found at a point into levels, and the wheel's place in them |
| `edit` | The edited image and what the mouse and keys do to it: pictures, marks and the course of their lines, canvas, tools, selection, snapping and undo |
| `toolbar` | Where the adjust step's toolbar goes, what is under a point on it, and typing a size into its fields |
| `scroll` | Pane arrows, preview layout, scroll steps, overlap matching and assembly of complete rows |
| `input` | Which mouse input and capture keys the hooks swallow, and which presses they report |
| `geom`, `image` | Rectangles, pixel buffers, the frozen or live backdrop |
| `dib` | Bitmaps as the Windows clipboard holds them |
| `marks` | Layout and repainting of the selection frame, handles, crosshair and loupe |
| `preview` | Layout of the preview in the corner |
| `settings` | The settings file format and its defaults |
| `updates` | Stable release parsing, semantic version comparison, daily checks and notification history |

| `capta-editor` module | Holds |
| --- | --- |
| `window` | The window: input to the rules, their result to the screen, saving, and closing |
| `bars` | The tools, their settings and the status line. `floating` puts the same controls into small bars over the image, and `display` is the menu to choose the layout and the style of marks |
| `strip`, `overlay` | Recent captures and Trash, handles and guides over the image |
| `preferences` | Draft capture settings, shortcut choices and Windows keyboard help |
| `language` | The language of each UI thread and its workers, shared with the tray |
| `view` | Zoom, scrolling and the textures the image is shown with |
| `draw`, `marks`, `text` | Drawing an edited image, how its marks look in each style, and its fonts and line breaking |
| `writing` | Typing into a balloon, Korean composition included |
| `library`, `storage` | Saved captures on disk, and the editor's thread that reads and writes them |
| `host` | What the window needs from the system: clipboard, dialogs, requests from other processes |
| `files`, `theme`, `icons` | PNG and JPEG files, colours and fonts, icons |

| `capta` module | Holds |
| --- | --- |
| `app` | The hidden window that turns messages into events, and capture mode itself |
| `scrolling` | Live frame timer, excluded control panel and automatic scrolling worker |
| `hook` | The thread with the low-level mouse and keyboard hooks |
| `detection` | The detection thread, and the window-only lookup the UI thread may call |
| `uia` | The UI Automation client, used only on the detection thread |
| `window` | Windows under a point and visible windows, from the window manager alone |
| `overlay` | The layered window and its painting, the toolbar included. Also creating capta's own windows and showing them on top |
| `countdown` | The small window that counts down a delayed capture |
| `saver` | The storage thread |
| `preview` | The small window with the last capture |
| `editor`, `dialogs` | The editor's process: starting it, its inbox, and Windows' open and save dialogs |
| `screen` | Monitors and their work areas, screen copies and the mouse pointer |
| `tray`, `clipboard`, `files`, `log` | Tray icon and notifications, clipboard, settings file, log file |
| `watchdog` | The thread that ends a stuck process |
| `hotkeys` | Windows shortcut registration and committing a settings change |
| `updates` | WinHTTP request, local check history, tray results and opening the fixed releases page on request |
| `messages` | Every private message and timer number, and posting to the tray's hidden window |

## Two processes

Both run the same `capta.exe`. The Windows build embeds `assets/capta.ico` as
resource 1. The tray loads that resource and the editor reads the same file at
compile time.

| Process | Job | Lifetime |
| --- | --- | --- |
| Tray | Captures, clipboard, preview, adding captures to the library | Always running |
| Editor | egui window for editing and browsing the library | Started on demand, ends when closed |

They share the library on disk and nothing else in memory. The tray process
saves a capture before it opens the editor, then passes only the capture's ID.

There is one editor at a time, which a named mutex ensures. Its process has a
hidden window, the inbox, on a thread of its own. If there is one, the tray posts
the ID there, and the editor saves what it shows and opens that capture. While
the editor closes, it has no inbox any more: a process started then waits for the
mutex and becomes the next editor. The inbox is a top-level window, because only
those hear that Windows shuts down. It then has the window save, and waits up to
4 s for it. winit's window says nothing of a shutdown.

The tray process never loads egui. The preview is a plain Windows window, and it
must be hidden before a capture starts so it does not appear in the shot.

The editor remembers an explicit language choice with its other preferences.
Without one, both processes read the Windows user interface language at startup. The tray reads it
once at startup and receives changes by window message. Storage and dialog
threads take the language of the UI that starts the work.

## Library

Each capture is a folder, named by the milliseconds since 1970 when it was taken,
and one row in `library.db` with its size, source app, window title and list of
edits. The folder holds the original pixels of each picture as `0.png`, `1.png`
and so on, which never change after they are written, and `small.png` with the
finished image for lists. Creating the folder is what reserves the number, so
two processes can add at the same time.

Write the PNG before the row, so a crash leaves at most an unused file and never
a row without an image. Copying to the clipboard does not wait for either, and a
failed save must not lose the copy.

A combined capture keeps its own copy of the added image, so deleting the source
does not break it.

In the editor, a thread does all of this. What it cannot write it keeps and
tries again every 2 s, in order for each capture, so edits never name a picture
that is not there. A library that could not be opened is tried again too. The
window saves 0.8 s after the last change, or at once while it is minimised, before
it shows another capture, and when it closes.

Version 2 adds an indexed `trashed` flag to each capture in one transaction.
The editor queues a move after any pending edits. A failed save blocks that move
and leaves the capture available. Trash keeps all pictures and edits intact.
A stale clipboard ID cannot reopen a trashed capture. Both lists read 40
thumbnails per page. The strip tracks selected IDs on that page. Storage
checks for pending writes on every selected capture before moving or restoring
the group in one SQLite transaction. On a cold start the storage thread reads the requested
capture while the graphics device starts. A closed strip skips the list.

The library lives in the user's local app data, outside the repository.

## Capture as a state machine

Delay, repeat, drag, highlight and scrolling are all ways to arrive at one
rectangle or image. Keep them in one state machine in `capta-core`, which takes
an event and returns the actions to carry out:

```text
event  (mouse moved, button, wheel, key, lookup answer, time passed) + time since start
  -> capture state
  -> step (redraw, look up a point, move the pointer,
           or end: take a rectangle, start scrolling, cancel, delay, time out)
```

`capta` turns Windows messages into events and carries out the actions. The
whole capture sequence, including cancel and timeout, can then be tested without
a desktop.

Repeat and delay sit outside a session. Repeating the last region takes it at
once without a session; the app keeps the last taken rectangle in memory only,
and `capture::repeat` refuses when there is none or the monitors no longer
cover it. A delay ends the session with `End::Delay`, so capture mode is fully
left (hooks removed, overlay hidden) while the countdown runs; the countdown
window never takes focus, is kept out of screen copies, and is destroyed and
flushed off screen before the next capture starts.

## Scrolling capture

`End::Scroll` closes the selection session and its hooks before the first
live copy. A separate click-through layered window draws a fixed dashed
frame outside the viewport and applies the normal 40% black live backdrop
to the rest of the virtual desktop. At monitor edges the frame moves inward and
requires capture exclusion. The scrolling session owns the frame and removes
it on every exit. The panel registers Enter and Esc for its lifetime, leaves focus
with the source and requests exclusion from screen copies. If exclusion fails
and the panel overlaps the region, startup fails. The tray timer samples every
80 ms. Dropping the session stops the timer and destroys the panel. Suspend,
display changes, exit, cancellation and timeouts discard the image.

The detection thread caches scroll support alongside element bounds. A separate
COM worker resolves the chosen pane again and moves it by 45% of the visible
page per step. It waits for the tray to accept a frame before the next step.
A stalled provider yields to manual input. Both axes use alternating horizontal
sweeps, returning to the initial column after every second row.

`scroll::Stitch` estimates displacement using changed pixels in overlapping
frames. It rejects ambiguous matches and retains the last good frame for retry.
The first horizontal pass sets the width. Partial later rows are clipped on
export. A 32 MP budget bounds allocations, and the 16-bit side limit matches
the clipboard reader and editor. Successful images use the normal clipboard,
saver and preview path. Repeat remembers the viewport.

## Frozen and live capture

The editor and tray open the same Settings dialog in the editor process.
The editor stages a validated update beside settings.toml and sends a bounded
request to the tray. The tray registers new combinations before renaming the
file. A conflict or write failure releases the new registrations. On success
the tray releases obsolete combinations and updates its labels. Swapping two
actions reuses both registrations. Manual shortcut file edits take effect at
restart or when the user presses Apply.

By default the tray registers Print Screen without modifiers so Alt cannot dismiss an
open menu before the hotkey reaches capta. Print Screen and the tray's capture
command start the same session.

The mode is read from settings when a capture starts and stays fixed until it
ends. It changes only where the pixels come from:

| | Frozen | Live |
| --- | --- | --- |
| At the start | Start copying every monitor on a helper thread, show the overlay, then show that picture | Show the overlay |
| At the end | Crop the picture already taken | Hide the overlay, then copy the screen |

Copying the whole desktop took 50-320 ms in milestone 3, so frozen mode starts
the copy on a helper thread as soon as the hotkey arrives, and installs the
hooks and shows the overlay meanwhile. The UI thread then waits at most 2 s for
the picture, less than the watchdog's 3 s. The overlay is excluded from screen
copies (`WDA_EXCLUDEFROMCAPTURE`), so it is not in the picture. Where exclusion
is unavailable, frozen mode copies first, and the live magnifier shows black
rather than itself.

Selection, dragging and highlighting work the same way in both. The overlay
stays click-through in frozen mode too, so element lookup still reaches the app.

## Update checks

Only the tray checks for releases. It records the attempt in `updates.json`
beside the settings before starting a worker, so restarting after a failure
keeps the 24-hour interval. A manual check can join a running request or
retry immediately. The tray defers results during capture and countdowns.
It remembers the offered version across restarts and drops it after upgrading.

WinHTTP requests only `https://api.github.com/repos/cpaikr/capta/releases/latest`
with redirects, cookies and authentication disabled. The worker uses four-second
operation timeouts, checks elapsed time between reads and limits the body to
512 KiB. Only the version and release flags are read. The versioned tray command
asks before opening the fixed GitHub Releases page in the default browser.
The user replaces the executable.

## Threads in the tray process

| Thread | Job | Rule |
| --- | --- | --- |
| UI | Windows, painting, capture state | Never calls UI Automation |
| Input hook | Swallows and forwards mouse input and capture keys during capture | Never waits for anything |
| Freeze (frozen mode) | Copies the screen once at the start of a capture | Ends when the copy is done |
| Watchdog | Ends the process when capture mode is stuck | Never logs or waits first |
| Detection | Owns the UI Automation client | Answers only the newest cursor point |
| Storage | Encodes the PNG and writes the library | Never delays the clipboard copy |
| Update check | Fetches one public release | Only one request at a time. The tray never waits for it |

The input hook thread holds both low-level hooks, mouse and keyboard, and
exists only during capture, plus up to 3 s after it when a swallowed button or
key is still held: it then swallows only that release (and a key's repeats),
which no app expects, and lets everything else through. A capture that starts
meanwhile is told which keys are still owed, and swallows their repeats without
taking them for a press. The capture keys are the arrows, Enter, Space, Esc and
D; with Ctrl, Alt or Windows held they pass to the app. Tab, digits and
Backspace are taken only while the session wants them (`Session::wanted_keys`:
Tab while a region is adjusted, the others while a size field is edited). The
UI thread stores that set in an atomic after each event, and the hook reads it
without waiting. A press let through keeps its repeats and release with the
app, even if the set changes while the key is held. The hooks are installed
before the overlay is shown, so a key pressed as soon as it appears is already
the capture's.

Capture mode is one value in `app.rs` whose fields are the hook, the timer,
the overlay and the watchdog arm; dropping it undoes them in that order, so
every way out of capture, including errors, removes the hooks first. A panic
aborts the process, which also removes the hooks and the overlay.

The arrow keys move the real pointer with `SetCursorPos`. The low-level mouse
hook does not report those moves, and with it installed the pointer lands a
moment later, so the app works out where the pointer goes, keeping it on a
monitor, and never reads it back at once.

The session ends a capture after 60 s without mouse or key input, so a
forgotten capture still ends while someone adjusting a region is not cut off,
and after 5 minutes in any case. The watchdog ends the process when the UI
thread has not handled a capture event or timer tick for 3 s, or when capture
mode has lasted 305 s. If the watchdog finds that it was itself
paused (a debugger, a suspended VM), it starts counting again instead. It
writes nothing before ending the process, so such an exit leaves no log line.

The overlay window is created once and hidden between captures, because
creating it took 100-130 ms. Its desktop-sized bitmap is allocated per capture,
and the window is given a one-pixel bitmap when hidden, so neither stays in
memory while idle.

## Editing

Keep the captured pixels unchanged. A `Document` lists the pictures and the marks
over them; the fields of `Picture` say what can still be shown and what is trimmed.
Pictures that show the same image are the parts that a cut-out left of one, and are
changed together (`Document::whole`). A document is small, so undo keeps whole
earlier copies of it, and drags work from the copy made at the press. The canvas
follows its content until it is cropped.

The editor remembers a shared canvas background in `Memory`. Changing it
invalidates tiles and pixelated covers without modifying the document. The
view draws a checkerboard behind transparent tiles. Flattening retains
premultiplied alpha until the PNG encoder converts to straight RGBA. For
transparent copies Windows offers PNG first and a white-backed DIB as a
fallback. JPEG uses the same white backing.

`Editor` turns presses, drags and commands into a changed `Document`. The window
draws the result and never changes it on its own. Text sizes are the one thing
the rules cannot know, so the window measures and `Editor` places.

A `Document` has one `Style` for its boxes, arrows, stickers and balloons. The
marks store the same in every style: `Mark::line` says where an arrow runs and
`Mark::extent` how much room a mark takes, for drawing, for finding what is under
the pointer and for the canvas. The style is a setting and not a step, so
`Editor::set_style` also gives it to the copies that undo keeps. An image without
marks takes the style that is set. The canvas follows the new style, unless a crop
or cut-out left it with more or less than its content, such as half a mark
(`cropped`). Changing the style there and back leads to the same document.

When a paste expands a cropped canvas, `Document::add_picture` records the old
canvas relative to each balloon it cuts through. The painter and hit tests use
that clip. Text keeps its size when a picture scales, so the clip moves with the
balloon without scaling. Paste still uses the full mark extent for spacing.

Everything that moves pictures ends with `keep_hidden`, which compares with the
document before and adds black where something hidden would show. A new operation
that moves pictures must do the same.

The bitmap on screen is drawn by the same code as the exported one, and so are the
samples in the display menu.

Anything copied or saved from the editor must contain only the flattened pixels,
never the original under a redaction. The library is the one place that keeps
the original.

## Highlighting

The session asks for each new cursor point with `LookUp::Element`. The UI
thread swaps the point into the detection thread's one-slot mailbox and moves
on. The detection thread sends the innermost element first, then its parents
(walked for at most 250 ms, abandoned when a newer point arrives), through a
channel and a payload-free `WM_APP_FOUND`. Each answer carries the capture's
number, so a late answer never reaches the next capture.

When 250 ms have passed without any element answer, the session asks for
`LookUp::Windows`. The UI thread answers it at once from `window`, which never
sends a message to another program, so a hung program cannot stall it. The
same lookup answers a click when nothing highlighted lies under it.

`capta-core` gets plain rectangles and turns them into levels with a kind
(element, child window, window, work area, screen). The core formats the loupe label
for the language the overlay supplies.
