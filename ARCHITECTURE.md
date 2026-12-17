# Architecture

**Status:** intended design. Only the two empty crates exist.

## Two crates

| Crate | Holds | Must not hold |
| --- | --- | --- |
| `capta-core` | Rules: rectangles, selection levels, capture states, the editable image and its annotations, scroll stitching | Windows calls, `unsafe`, threads, clocks |
| `capta` | Windows: tray, hotkeys, overlay, mouse hook, UI Automation, screen copy, clipboard, editor window | Rules that could be tested without a desktop |

Split further only when a real need appears.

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

## Threads

| Thread | Job | Rule |
| --- | --- | --- |
| UI | Windows, painting, capture state | Never calls UI Automation |
| Mouse hook | Swallows and forwards input during capture | Never waits for anything |
| Detection | Owns the UI Automation client | Answers only the newest cursor point |

A watchdog also ends the process if the overlay stays up after the UI thread
stops responding.

## Editing

Keep the captured pixels unchanged and store annotations, crop and effects as a
list of edits applied when drawing or exporting. This makes undo simple and
keeps step numbers correct when one is deleted.

Redaction is the exception on output: anything copied or saved must contain only
the flattened pixels, never the original underneath.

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
