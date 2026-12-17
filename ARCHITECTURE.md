# Architecture

**Status:** milestones 1 and 2 are built: the tray process, the capture state
machine, the overlay, the mouse hook, the clipboard copy, and highlighting with
its detection thread. The editor, the library and the storage thread are still
intended design.

## Two crates

| Crate | Holds | Must not hold |
| --- | --- | --- |
| `capta-core` | Rules: rectangles, selection levels, capture states, the editable image and its annotations, scroll stitching | Windows calls, `unsafe`, threads, clocks |
| `capta` | Windows: tray, hotkeys, overlay, mouse hook, UI Automation, screen copy, clipboard, preview, library storage, editor window | Rules that could be tested without a desktop |

Split further only when a real need appears.

### Where things are

| `capta-core` module | Holds |
| --- | --- |
| `capture` | The capture `Session`: events in, redraw, lookups or end out; stale answers, the 250 ms fallback and the 60 s limit |
| `highlight` | Turning what was found at a point into levels, and the wheel's place in them |
| `input` | Which mouse input the hook swallows, and which button and wheel events it reports |
| `geom`, `image` | Rectangles, pixel buffers, the frozen or live backdrop, the clipboard DIB |
| `marks` | Layout of the selection frame, crosshair and loupe, and what to repaint |
| `settings` | The settings file format and its defaults |

| `capta` module | Holds |
| --- | --- |
| `app` | The hidden window that turns messages into events, and capture mode itself |
| `hook` | The low-level mouse hook thread |
| `detection` | The detection thread, and the window-only lookup the UI thread may call |
| `uia` | The UI Automation client, used only on the detection thread |
| `window` | Windows under a point and visible windows, from the window manager alone |
| `overlay` | The layered window and its painting |
| `screen` | Monitors and their work areas, screen copies and the mouse pointer |
| `tray`, `clipboard`, `files`, `log` | Tray icon and notifications, clipboard, settings file, log file |
| `watchdog` | The thread that ends a stuck process |
| `messages` | Every private message, hotkey and timer number |

## Two processes

Both run the same `capta.exe`.

| Process | Job | Lifetime |
| --- | --- | --- |
| Tray | Captures, clipboard, preview, adding captures to the library | Always running |
| Editor | egui window for editing and browsing the library | Started on demand, ends when closed |

They share the library on disk and nothing else in memory. The tray process
saves a capture before it opens the editor, then passes only the capture's ID.
If an editor is already open, it shows that capture instead of starting another.

The tray process never loads egui. The preview is a plain Windows window, and it
must be hidden before a capture starts so it does not appear in the shot.

## Library

Each capture is one PNG with the original pixels and one SQLite row with its
date, size, source app, window title and list of edits. The PNG never changes
after it is written.

Write the PNG before the row, so a crash leaves at most an unused file and never
a row without an image. Copying to the clipboard does not wait for either, and a
failed save must not lose the copy.

A combined capture keeps its own copy of the added image, so deleting the source
does not break it.

The library lives in the user's local app data, outside the repository.

## Capture as a state machine

Delay, repeat, drag, highlight and scrolling are all ways to arrive at one
rectangle or image. Keep them in one state machine in `capta-core`, which takes
an event and returns the actions to carry out:

```text
event  (mouse moved, button, wheel, lookup answer, time passed) + time since start
  -> capture state
  -> step (redraw, look up a point, or end: take a rectangle, cancel, time out)
```

`capta` turns Windows messages into events and carries out the actions. The
whole capture sequence, including cancel and timeout, can then be tested without
a desktop.

## Frozen and live capture

The mode is read from settings when a capture starts and stays fixed until it
ends. It changes only where the pixels come from:

| | Frozen | Live |
| --- | --- | --- |
| At the start | Show the overlay, then copy every monitor and show that picture | Show the overlay |
| At the end | Crop the picture already taken | Hide the overlay, then copy the screen |

Frozen mode copies after showing the overlay because copying the whole desktop
took 90-270 ms. The overlay is excluded from screen copies
(`WDA_EXCLUDEFROMCAPTURE`), so it is not in the picture. Where exclusion is
unavailable, frozen mode copies first, and the live magnifier shows black
rather than itself.

Selection, dragging and highlighting work the same way in both. The overlay
stays click-through in frozen mode too, so element lookup still reaches the app.

## Threads in the tray process

| Thread | Job | Rule |
| --- | --- | --- |
| UI | Windows, painting, capture state | Never calls UI Automation |
| Mouse hook | Swallows and forwards input during capture | Never waits for anything |
| Watchdog | Ends the process when capture mode is stuck | Never logs or waits first |
| Detection | Owns the UI Automation client | Answers only the newest cursor point |
| Storage (milestone 3) | Encodes the PNG and writes the library | Never delays the clipboard copy |

The mouse hook thread exists only during capture, plus up to 3 s after it when
a swallowed button is still held: it then swallows only that button's release,
which no app expects, and lets everything else through. Capture mode is one value in
`app.rs` whose fields are the hook, the Esc hotkey, the timer, the overlay and
the watchdog arm; dropping it undoes them in that order, so every way out of
capture, including errors, removes the hook first. A panic aborts the process,
which also removes the hook and the overlay.

The watchdog ends the process when the UI thread has not handled a capture
event or timer tick for 3 s, or when capture mode has lasted 65 s. The UI
thread itself ends capture at 60 s. If the watchdog finds that it was itself
paused (a debugger, a suspended VM), it starts counting again instead. It
writes nothing before ending the process, so such an exit leaves no log line.

The overlay window is created once and hidden between captures, because
creating it took 100-130 ms. Its desktop-sized bitmap is allocated per capture,
and the window is given a one-pixel bitmap when hidden, so neither stays in
memory while idle.

## Editing

Keep the captured pixels unchanged and store annotations, crop and effects as a
list of edits applied when drawing or exporting. This makes undo simple and
keeps step numbers correct when one is deleted.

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

When the newest point has waited 250 ms, the session asks for
`LookUp::Windows`. The UI thread answers it at once from `window`, which never
sends a message to another program, so a hung program cannot stall it. The
same lookup answers a click when nothing highlighted lies under it.

`capta-core` gets plain rectangles and turns them into levels with a kind
(element, child window, window, work area, screen). The overlay words the kind
in its label; the core holds no display text.

The port from the prototype followed the plan made before it: the rules moved
into the state machine, levels store a kind, and window lookup, UI Automation
and monitor information are separate modules.
