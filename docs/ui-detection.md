# UI element detection

What was learned on 2026-12-17, before capta started, from a read-only probe of
open windows and from the prototype in
[`reference/snap-prototype`](../reference/snap-prototype/README.md). All of it
comes from one PC with two monitors.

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

## Speed

Time for one element lookup with the overlay showing:

| Run | Median | 95th percentile |
| --- | --- | --- |
| Quieter PC, 48 points | 9 ms | 14 ms |
| Later run, 28 points | 53 ms | 123 ms |
| Heaviest load, 6 points | about 200 ms | not recorded |

Lookups were just as slow without the overlay, so the overlay is not the cause.
Other programs were using 80-87% of the CPU in the later runs. Excel sometimes
took about 450 ms, and one lookup on the desktop took 2.3 s.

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

## Not tested

- Teams.
- Apps running as administrator. A normal process generally cannot see inside
  them.
- Monitors with different scaling, or placed left of or above the main one.
- Timeouts and the slow-lookup fallback with real input.
- Whether capta picks the same elements as Snagit.

Custom-drawn apps, games and remote desktops often expose nothing inside the
window, so the whole window is the expected result there.
