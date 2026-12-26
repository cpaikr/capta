# Repository instructions

## Read first

- `PLAN.md` for scope, decisions, open questions and the next step.
- `ARCHITECTURE.md` for where code belongs. Update it when the code settles or
  changes something it describes, and keep its status line truthful.
- `docs/ui-detection.md` before touching element detection, the overlay or the
  mouse hook.
- `DESIGN.md` before changing how the editor looks.

## Rules

- `capta-core` has no Windows dependency and no `unsafe`. Put a rule there when
  it can be tested without a desktop; `capta` carries it out.
- capta swallows mouse input during capture. Every way out of capture mode,
  including errors and timeouts, must remove the hook and hide the overlay.
- The mouse hook callback never waits: no locks, no UI Automation, no painting.
- All coordinates are physical pixels on the virtual desktop and can be
  negative.
- `reference/` is for reading. Do not edit it, depend on it, or copy its
  structure.
- Do not copy code from ShareX, Greenshot or Flameshot. They are GPL-3.0, which
  does not fit this repository's license. jietuba (MIT) and winshot
  (BSD-3-Clause) can be reused with their notices.
- Never commit screenshots of real work, or log window titles, element names or
  captured text. Window titles are stored only in the capture library, which
  stays on the user's PC.

## Checks

[CI](.github/workflows/ci.yml) checks workspace formatting and runs Clippy
and tests for `capta-core` on Linux on pull requests and pushes to `main`.
For the full workspace, run these locally.

```powershell
cargo fmt --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

Start the [Windows tests and desktop run](.github/workflows/windows.yml)
manually from any computer when needed.

```powershell
gh workflow run windows.yml --ref BRANCH
```

This runs the tests on a Windows machine that is thrown away afterwards. A second
machine uses capta with real keys and clicks: captures, the tray menu, the
preview and the editor, with Korean typed into it (`scripts/windows-check.ps1`). Pictures and logs are in the
run's `windows` artifact. With `-f exe=true` it also
builds the `capta.exe` to use on a PC, in the `capta` artifact. Keep this
workflow manual because each run pays for multiple Windows machines.

Tests must not need a real mouse or a particular app open. Report what was only
checked by hand, and what was not checked at all.

Put scratch output, including test screenshots, under `.tmp/`.
