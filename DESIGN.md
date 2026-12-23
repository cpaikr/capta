---
name: capta
description: The look of the editor's window and the capture toolbar.
colors:
  bar: "#202020"
  stage: "#2E2E2E"
  menu: "#2B2B2B"
  line: "#3A3A3A"
  edge: "#505050"
  hover: "#383838"
  pressed: "#484848"
  text: "#F2F2F2"
  quiet: "#B8B8B8"
  disabled: "#707070"
  accent: "#FF8C00"
  accent-hover: "#FFA02B"
  on-accent: "#201400"
  chosen: "#4A3210"
  on-chosen: "#FFB04D"
  error: "#FF9C8F"
  mark-red: "#E53935"
typography:
  title:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "20px"
    fontWeight: 400
  action:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "14px"
    fontWeight: 400
  body:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "13px"
    fontWeight: 400
  note:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "12px"
    fontWeight: 400
  label:
    fontFamily: "Segoe UI, Malgun Gothic"
    fontSize: "11px"
    fontWeight: 400
rounded:
  mark: "3px"
  control: "4px"
components:
  button-main:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.action}"
    rounded: "{rounded.control}"
    height: "34px"
  button-main-hover:
    backgroundColor: "{colors.accent-hover}"
  tool:
    textColor: "{colors.text}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    width: "50px"
    height: "46px"
  tool-hover:
    backgroundColor: "{colors.hover}"
  tool-chosen:
    backgroundColor: "{colors.chosen}"
    textColor: "{colors.on-chosen}"
  setting:
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.control}"
    height: "28px"
---

# Design System: capta

The values live in `crates/capta-editor/src/theme.rs`. The capture toolbar in
`crates/capta/src/overlay.rs` draws the same look with GDI.

## Overview

**Creative North Star: "The lit page"**

The capture is the only bright thing in the window. Around it everything is dark
grey and flat, so a figure on the page is easier to see than any button. The
editor continues the toolbar that is on screen during a capture, so that both
read as one program.

There is no ribbon, no side panel and no window of properties. Tools stand in
one row with their names, and settings appear only for the tool in use or the
mark that is selected.

**Key Characteristics:**

- One row of tools, one thin row of settings, the image, one status line.
- Orange means chosen, selected, or the thing to press when done.
- Every button in use has a word on it or beside it.

## Colors

Neutral greys and one orange.

### Primary

- **Capture orange** (#FF8C00): the Copy button, the button that carries out a
  crop or cut-out, a switched-on check, and what is selected on the image.
  Text on it is near-black (#201400).
- **Dim orange** (#4A3210 with #FFB04D on it): the chosen tool or setting.

### Neutral

- **Bar** (#202020): both rows, the strip and the status line.
- **Stage** (#2E2E2E): behind the image.
- **Line** (#3A3A3A) between parts of the window, **edge** (#505050) around
  controls and menus.
- **Text** (#F2F2F2), **quiet text** (#B8B8B8) for hints and sizes, **disabled**
  (#707070).
- **Error** (#FF9C8F): messages in the status line that need the user.

Colours of marks are content and not part of the interface: eight inks, red
(#E53935) first, and five lighter ones for the highlighter.

### Named Rules

**The One Orange Rule.** If something is orange, it is chosen, selected or the
next thing to press. Nothing is orange as decoration.

## Typography

Segoe UI, with Malgun Gothic for Korean. Text in balloons uses the same two.

### Hierarchy

- **Title** (20 px): only "Start with an image" in the empty window.
- **Action** (14 px): the Copy button.
- **Body** (13 px): settings, the status line, messages.
- **Note** (12 px): what a setting means, beside it.
- **Label** (11 px): the name under a tool.

## Layout

- Tools 58 px, settings 40 px, status 28 px, and the strip of recent captures
  118 px when it is open. The image has the rest.
- The order in the tool row is: bring an image in, mark it, change the image,
  undo, save, and Copy at the right end.
- From 1050 px on, every button has its name under it. From 938 px on, which is
  half of a 1920-pixel screen, only the tools do. Below that the names are in
  tooltips. The window is never smaller than 820 x 420.
- What a control says may change, but its place and width stay, as when Copy
  reads "Copied" for 1.5 s.

## Elevation & Depth

Flat. Parts are told apart by the step from bar to stage. Only menus and
tooltips have a shadow, because they lie over other things.

## Shapes

Controls have 4 px corners, check boxes 3 px. Icons are outlines with one stroke
of 1.5 on a grid of 20, white, or in the colour of the text beside them.

## Components

- **Tool:** icon over its name, 50 x 46, or 34 x 46 without the name. Hover #383838,
  pressed #484848, chosen dim orange.
- **Main button:** the only filled button in a row. One in the tool row, and one
  in the settings row while a crop or cut-out waits.
- **Setting:** a word, 28 px high, chosen like a tool. A check box for on and off.
- **Swatch:** a 16 px disc with a thin grey edge. Black, the colour of the bar,
  is a smaller disc in a wide light ring, so it does not look empty. The chosen
  one has an orange ring.
- **New and add:** a blank page starts a new image, and a plus adds to this one.
- **Focus:** a 2 px white ring inside any control reached with the keyboard.
- **Disabled:** grey, in its place, with its tooltip.

## Do's and Don'ts

### Do:

- **Do** give a new control a name for its tooltip and for screen readers.
- **Do** say in the status line what a drag or a key will do next.
- **Do** put settings that belong to a tool in the settings row.
- **Do** check a new row at 960 and at 820 px.

### Don't:

- **Don't** use orange for something that is neither chosen nor the next step.
- **Don't** add a second filled button to a row.
- **Don't** open a dialog for a setting, or to confirm what undo can take back.
- **Don't** move or resize a control because its text or state changed.
