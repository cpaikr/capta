# UI element detection

What was learned on 2026-12-17, before capta started, from a read-only probe of
open windows and from the prototype in
[`reference/snap-prototype`](../reference/snap-prototype/README.md), then what
milestone 2 measured in capta itself. All of it comes from one PC with two
monitors.

## It works under an overlay

UI Automation finds the element under the cursor while a full-screen overlay is
showing, as long as the overlay is click-through (`WS_EX_LAYERED` and
`WS_EX_TRANSPARENT`). No lookup in any self-test returned the overlay itself.

Because the overlay is click-through, a low-level mouse hook has to swallow
clicks and the wheel, or they reach the app underneath.

## Coverage

Share of each window that had a highlight target smaller than half the window:

| App | Child windows | UI Automation |
| --- | --- | --- |
| Excel | 20-30% | 100% |
| Claude (Electron) | 0% | 68% |
| Chrome | 0% | 52% |
| Todoist (Electron) | 0% | 43% |
| KakaoTalk | 72% | 72% |
| Windows Terminal | 3% | 5% |

This shows that a target exists, not that it is the one a person wants. A low
figure can be correct: a terminal is mostly one pane.

## Speed in the prototype

Time for one element lookup with the overlay showing:

| Run | Median | 95th percentile |
| --- | --- | --- |
| Quieter PC, 48 points | 9 ms | 14 ms |
| Later run, 28 points | 53 ms | 123 ms |
| Heaviest load, 6 points | about 200 ms | not recorded |

Lookups were just as slow without the overlay, so the overlay is not the cause.
Other programs were using 80-87% of the CPU in the later runs. Excel sometimes
took about 450 ms, and one lookup on the desktop took 2.3 s.

## Speed in capta

Measured in milestone 2 with the release build. The ignored test
`lookup_times` in `crates/capta/src/detection.rs` repeats the probe without
the overlay; it prints counts and times only.

| What | Median | 95th percentile | Max |
| --- | --- | --- | --- |
| Grid of 48 points, innermost element | 15 ms | 22 ms | 43 ms |
| Same points, all parents | 52 ms | 71 ms | 93 ms |
| Same points, windows only | 0.4 ms | | |
| A test button, innermost element, repeated | 30-58 ms | 60 ms | |
| The same with 2 s between lookups | 34 ms | | 216 ms |
| First element of a capture, live runs | 105-470 ms | | |
| Later lookups in the same capture | 6-90 ms | | |

Every grid point found elements, with 4-9 levels each. The grid ran with the
CPU at about 8 %; the live runs had other programs using 70-100 % of it.
Waking 18 visible windows at startup took 1.5 s on the detection thread.

The first element of a capture is the slow one, as in the prototype's heaviest
runs. The cause was not pinned down: the app under the cursor has usually been
idle, and the hotkey's Ctrl and Alt reach it first. The 250 ms fallback covers
the gap, so the window shows first and the element replaces it.

A test app hung with a blocking sleep did not slow capta: the overlay appeared
in 51-83 ms, the fallback highlighted the button's child window after 250 ms,
a click took it exactly, and UI Automation gave up after about 420 ms. The next
capture during the same hang showed its overlay in 110-205 ms and Esc removed
it at once. After the hang, elements were found again.

## Rules for capta

- **Look up one point at a time.** Reading all of Excel's elements at once took
  up to 6.7 s.
- **Drop old points.** Only the newest cursor position matters.
- **Show the innermost element first,** then add its parents. Walking up the
  parents took 30-250 ms.
- **Fall back after about 250 ms** to the plain window, and replace it if the
  answer arrives while the cursor is still there.
- **Wake apps early.** Electron apps expose little until first asked: one went
  from 16 elements to 365. Query visible windows at startup and when a capture
  starts.
- **Clean up the rectangles.** Clip them to the window and desktop, and drop
  ones that are tiny, miss the cursor, or repeat the level below.
- **Remove a hook that starts late.** If installing it times out, the hook
  thread must remove its own hook, or clicks stay blocked everywhere.
- **Pass through a release whose press came before the capture,** or the app
  underneath is left with a stuck button.

How capta follows them:

- The UI thread puts each point in a one-slot mailbox that the detection
  thread empties; a newer point overwrites one that was not taken yet.
- The detection thread sends the innermost element at once, then walks its
  parents for at most 250 ms and stops early when a newer point is waiting.
  Each answer carries its capture's number and point. capta drops answers for an
  older capture, and for an older point only once the fallback has taken over.
- After 250 ms without an answer for the newest point, the session asks for
  the windows there. `window.rs` answers on the UI thread without sending a
  message to any other program. An element answer for the same point replaces
  it.
- UI Automation's connection timeout is 400 ms and its transaction timeout
  800 ms, so a hung app frees the detection thread within about half a second.
- Visible windows are woken at startup and after each capture starts.
- `capta-core/src/highlight.rs` does the cleanup and adds the window, the
  screen without the taskbar and the whole screen. Child windows inside a
  coarse element come before it, which matters when an app answers with one
  element for its whole client area.

Known limit: after widening with the wheel, moving onto a hung window that
lies inside the chosen level keeps that level, because a fallback inside the
picked rectangle does not replace it. A click then takes the wider level.

The cache also requests the Scroll pattern and its horizontal and vertical
availability flags. Only an on-screen pane enclosing the cursor inside the
window can offer automatic arrows. The live scroll worker runs after selection
has closed. It looks for a matching rectangle under its centre before calling
the provider. A missing pattern leaves manual capture available.

## Not tested

- Teams, Excel, Chrome and Electron apps with clicks and the wheel. They were
  only probed read-only.
- Apps running as administrator. A normal process generally cannot see inside
  them.
- Monitors with different scaling, or placed left of or above the main one, so
  negative coordinates were tested only in unit tests.
- Anything on the main screen; live tests ran on the second screen only.
- Whether capta picks the same elements as Snagit.

Custom-drawn apps, games and remote desktops often expose nothing inside the
window, so the whole window is the expected result there.
