# Architecture

**Status:** intended design. Only the two empty crates exist.

## Two crates

| Crate | Holds | Must not hold |
| --- | --- | --- |
| `capta-core` | Rules: rectangles, selection levels, capture states, the editable image and its annotations, scroll stitching | Windows calls, `unsafe`, threads, clocks |
| `capta` | Windows: tray, hotkeys, overlay, mouse hook, UI Automation, screen copy, clipboard, preview, library storage, editor window | Rules that could be tested without a desktop |

Split further only when a real need appears.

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
event  (hotkey, mouse moved, button, wheel, detection result, time passed)
  -> capture state
  -> actions (show highlight, look up point, take capture, leave capture mode)
```

`capta` turns Windows messages into events and carries out the actions. The
whole capture sequence, including cancel and timeout, can then be tested without
a desktop.

## Frozen and live capture

The mode is read from settings when a capture starts and stays fixed until it
ends. It changes only where the pixels come from:

| | Frozen | Live |
| --- | --- | --- |
| At the start | Copy every monitor, then show the overlay with that picture | Show the overlay |
| At the end | Crop the picture already taken | Hide the overlay, then copy the screen |

Selection, dragging and highlighting work the same way in both. The overlay
stays click-through in frozen mode too, so element lookup still reaches the app.

## Threads in the tray process

| Thread | Job | Rule |
| --- | --- | --- |
| UI | Windows, painting, capture state | Never calls UI Automation |
| Mouse hook | Swallows and forwards input during capture | Never waits for anything |
| Detection | Owns the UI Automation client | Answers only the newest cursor point |
| Storage | Encodes the PNG and writes the library | Never delays the clipboard copy |

A watchdog also ends the process if the overlay stays up after the UI thread
stops responding.

## Editing

Keep the captured pixels unchanged and store annotations, crop and effects as a
list of edits applied when drawing or exporting. This makes undo simple and
keeps step numbers correct when one is deleted.

Anything copied or saved from the editor must contain only the flattened pixels,
never the original under a redaction. The library is the one place that keeps
the original.

## What to change when porting the prototype

- **`main.rs` mixes capture rules with Windows calls.** Move the rules into the
  state machine.
- **`Selection` is sound and well tested,** but its levels carry display text
  such as "Screen without taskbar". Store a kind and let the app word it.
- **`detect.rs` does three jobs:** window lookup, UI Automation and monitor
  information. Separate them.
- **`hook.rs` only knows click, cancel and wheel.** Dragging needs press and
  release as separate events, with their positions.
- **Message numbers are spread over several files.** Define them in one place.
- **Errors go to the console.** A tray app has none, so it needs a log file and
  a visible message when a capture fails.
